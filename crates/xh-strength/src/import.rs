use std::collections::BTreeMap;
use xh_model::model::{ExecutionMode, Session, WorkoutSet};
use xh_model::HealthError;

/// Minimal CSV line parser (handles quoted fields with escaped quotes).
fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            in_quotes = true;
        } else if c == ',' {
            fields.push(cur.trim().to_string());
            cur = String::new();
        } else {
            cur.push(c);
        }
    }
    fields.push(cur.trim().to_string());
    fields
}

fn find_col(headers: &[String], names: &[&str]) -> Option<usize> {
    headers.iter().position(|h| {
        let t = h.trim().to_lowercase();
        names.iter().any(|n| t == *n || t.starts_with(n))
    })
}

fn slug(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// Import a Strong or Hevy CSV export into session trees (one session per
/// date + workout name, exercises in first-seen order, sets by set order).
#[allow(clippy::type_complexity)]
pub fn parse_strong_hevy_csv(text: &str) -> Result<Vec<Session>, HealthError> {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header_line = lines.next().ok_or_else(|| HealthError::Parse {
        format: "strong_hevy_csv",
        at: 0,
        msg: "empty csv".to_string(),
    })?;
    let headers = parse_csv_line(header_line);
    let date_col = find_col(
        &headers,
        &["date", "start_time", "start", "day", "workout date"],
    )
    .ok_or_else(|| HealthError::Parse {
        format: "strong_hevy_csv",
        at: 0,
        msg: "no date column".to_string(),
    })?;
    let workout_col = find_col(&headers, &["workout name", "workout", "title"]);
    let exercise_col = find_col(&headers, &["exercise name", "exercise_title", "exercise"])
        .ok_or_else(|| HealthError::Parse {
            format: "strong_hevy_csv",
            at: 0,
            msg: "no exercise column".to_string(),
        })?;
    let set_col = find_col(&headers, &["set order", "set_index", "set"]);
    let weight_col = find_col(&headers, &["weight_kg", "weight (kg)", "weight"]);
    let reps_col = find_col(&headers, &["reps", "repetitions"]);
    let duration_col = find_col(&headers, &["duration", "time (sec)", "seconds"]);

    // key -> (date, title, exercises in order)
    let mut order: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, (String, String, Vec<(String, Vec<(f64, WorkoutSet)>)>)> =
        BTreeMap::new();

    for line in lines {
        let f = parse_csv_line(line);
        let get = |col: Option<usize>| -> String {
            col.and_then(|i| f.get(i)).cloned().unwrap_or_default()
        };
        let raw_date = get(Some(date_col));
        let date = if raw_date.len() >= 10 {
            raw_date[..10].to_string()
        } else {
            raw_date.clone()
        };
        let title = {
            let t = get(workout_col);
            if t.is_empty() {
                "Imported Workout".to_string()
            } else {
                t
            }
        };
        let exercise = get(Some(exercise_col));
        if exercise.trim().is_empty() {
            continue;
        }
        let weight: Option<f64> = get(weight_col).parse::<f64>().ok();
        let reps: Option<u32> = get(reps_col).parse::<f64>().ok().map(|v| v as u32);
        let duration: Option<u32> = get(duration_col).parse::<f64>().ok().map(|v| v as u32);
        let set_order: f64 = get(set_col).parse::<f64>().unwrap_or(0.0);
        let set = WorkoutSet {
            weight_kg: weight,
            reps,
            duration_sec: duration,
            distance_m: None,
            rpe: None,
            rir: None,
            kind: xh_model::model::SetKind::Working,
            done: true,
            notes: String::new(),
        };
        let key = format!("{date}|{title}");
        if !grouped.contains_key(&key) {
            order.push(key.clone());
        }
        let entry = grouped
            .entry(key)
            .or_insert_with(|| (date.clone(), title.clone(), Vec::new()));
        let pos = entry
            .2
            .iter()
            .position(|(n, _)| n == &exercise)
            .unwrap_or_else(|| {
                entry.2.push((exercise.clone(), Vec::new()));
                entry.2.len() - 1
            });
        entry.2[pos].1.push((set_order, set));
    }

    let mut sessions = Vec::new();
    for (idx, key) in order.iter().enumerate() {
        let (date, title, exercises) = &grouped[key];
        let mut session = Session::new(
            format!("import-{}-{}", date.replace('-', ""), slug(title)),
            title.clone(),
            date.clone(),
        );
        let b = session.add_block("Imported", ExecutionMode::Sequential);
        let _ = idx;
        for (name, sets) in exercises {
            let mut sorted = sets.clone();
            sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            session.add_exercise(
                b,
                slug(name),
                name.clone(),
                sorted.into_iter().map(|(_, s)| s).collect(),
            );
        }
        sessions.push(session);
    }
    Ok(sessions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_strong_style_csv() {
        let csv = "Date,Workout Name,Exercise Name,Set Order,Weight,Reps\n2026-12-30,Push Day,Bench Press,1,80,8\n2026-12-30,Push Day,Bench Press,2,80,7\n2026-12-30,Push Day,Overhead Press,1,40,10\n2026-12-31,Legs,Squat,1,100,5\n";
        let sessions = parse_strong_hevy_csv(csv).expect("parse");
        assert_eq!(sessions.len(), 2);
        let push = &sessions[0];
        assert_eq!(push.title, "Push Day");
        assert_eq!(push.blocks[0].exercises.len(), 2);
        assert_eq!(push.blocks[0].exercises[0].sets.len(), 2);
        assert_eq!(push.blocks[0].exercises[0].sets[0].weight_kg, Some(80.0));
        assert_eq!(push.blocks[0].exercises[0].sets[1].reps, Some(7));
    }

    #[test]
    fn imports_hevy_style_csv() {
        let csv = "title,start_time,exercise_title,set_index,weight_kg,reps\nUpper,2026-12-30 10:00:00,Row,0,60,10\nUpper,2026-12-30 10:00:00,Row,1,60,9\n";
        let sessions = parse_strong_hevy_csv(csv).expect("parse");
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].date, "2026-12-30");
        assert_eq!(sessions[0].blocks[0].exercises[0].sets.len(), 2);
    }
}
