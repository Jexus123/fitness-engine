//! Progress depth: year heatmap, three-mode muscle map, per-exercise
//! estimated-1RM curves, structural balance, and body-weight tracking
//! (stats + goal chart). Pure functions over sessions/activities/entries.

use crate::performance::{brzycki_1rm, epley_1rm};
use crate::rings::DayActivity;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use xh_model::model::{date_to_day_number, day_number_to_date, Exercise, Muscle, Session};

/// Sort by date, keeping the last entry for any duplicate date.
fn dedup_sorted<T: Clone>(mut entries: Vec<T>, date_of: impl Fn(&T) -> &str) -> Vec<T> {
    entries.sort_by(|a, b| date_of(a).cmp(date_of(b)));
    let mut out: Vec<T> = Vec::new();
    for e in entries {
        if let Some(last) = out.last_mut() {
            if date_of(last) == date_of(&e) {
                *last = e;
                continue;
            }
        }
        out.push(e);
    }
    out
}

// ---------- Year heatmap ----------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeatCell {
    pub date: String,
    /// 0 = nothing logged, 4 = a full day (rings closed territory).
    pub level: u8,
    pub move_kcal: f64,
    pub exercise_min: f64,
    pub workouts: u32,
}

/// 365-day activity heatmap ending at `end_date` (inclusive), oldest first.
/// Level combines logged move calories, exercise minutes and workout count.
pub fn year_heatmap(
    activities: &[DayActivity],
    sessions: &[Session],
    end_date: &str,
) -> Vec<HeatCell> {
    let Some(end) = date_to_day_number(end_date) else {
        return Vec::new();
    };
    let act: BTreeMap<&str, &DayActivity> =
        activities.iter().map(|a| (a.date.as_str(), a)).collect();
    let mut workout_counts: BTreeMap<String, u32> = BTreeMap::new();
    for s in sessions {
        *workout_counts.entry(s.date.clone()).or_insert(0) += 1;
    }
    let start = end - 364;
    (start..=end)
        .map(|n| {
            let date = day_number_to_date(n);
            let day = act.get(date.as_str());
            let move_kcal = day.map_or(0.0, |d| d.move_kcal);
            let exercise_min = day.map_or(0.0, |d| d.exercise_min);
            let workouts = workout_counts.get(&date).copied().unwrap_or(0);
            let points = move_kcal / 200.0 + exercise_min / 10.0 + workouts as f64;
            let level = if points <= 0.0 {
                0
            } else if points < 1.5 {
                1
            } else if points < 3.5 {
                2
            } else if points < 6.0 {
                3
            } else {
                4
            };
            HeatCell {
                date,
                level,
                move_kcal,
                exercise_min,
                workouts,
            }
        })
        .collect()
}

// ---------- Three-mode muscle map ----------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MuscleMapEntry {
    pub muscle: Muscle,
    pub hard_sets_7d: u32,
    pub hard_sets_30d: u32,
    pub last_trained: Option<String>,
    pub days_since: Option<i64>,
    /// 0..1 intensity for drawing the map.
    pub intensity: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MuscleMap {
    /// Trained in the last 7 days.
    pub volume: Vec<MuscleMapEntry>,
    /// Last trained 8-21 days ago (recovery / fading).
    pub recovering: Vec<MuscleMapEntry>,
    /// Not trained in the last 21 days (or never).
    pub untrained: Vec<MuscleMapEntry>,
}

/// Three-mode muscle map data (openGym-style): every landmark muscle is
/// partitioned into volume / recovering / untrained relative to `today`.
pub fn muscle_map(sessions: &[Session], catalog: &[Exercise], today: &str) -> MuscleMap {
    let primary_of =
        |id: &str| -> Option<Muscle> { catalog.iter().find(|e| e.id == id).map(|e| e.primary) };
    let today_n = date_to_day_number(today);
    let mut volume = Vec::new();
    let mut recovering = Vec::new();
    let mut untrained = Vec::new();
    for lm in crate::engine::all_landmarks() {
        let muscle = lm.muscle;
        let mut sets_7d = 0u32;
        let mut sets_30d = 0u32;
        let mut last: Option<(i64, String)> = None;
        for s in sessions {
            let Some(n) = date_to_day_number(&s.date) else {
                continue;
            };
            let Some(tn) = today_n else { continue };
            if n > tn {
                continue;
            }
            let age = tn - n;
            for b in &s.blocks {
                for e in &b.exercises {
                    if primary_of(&e.exercise_id) != Some(muscle) {
                        continue;
                    }
                    let hard = e.sets.iter().filter(|x| x.kind.is_hard_set()).count() as u32;
                    if hard == 0 {
                        continue;
                    }
                    if age < 7 {
                        sets_7d += hard;
                    }
                    if age < 30 {
                        sets_30d += hard;
                    }
                    if last.as_ref().is_none_or(|(ln, _)| n > *ln) {
                        last = Some((n, s.date.clone()));
                    }
                }
            }
        }
        let (last_trained, days_since) = match (&last, today_n) {
            (Some((n, d)), Some(tn)) => (Some(d.clone()), Some(tn - n)),
            _ => (None, None),
        };
        let mav = lm.mav.max(1) as f64;
        let (entry, mode) = match days_since {
            Some(age) if age < 7 => {
                let intensity = (sets_7d as f64 / mav).min(1.0);
                (
                    MuscleMapEntry {
                        muscle,
                        hard_sets_7d: sets_7d,
                        hard_sets_30d: sets_30d,
                        last_trained,
                        days_since,
                        intensity,
                    },
                    0,
                )
            }
            Some(age) if age <= 21 => {
                let intensity =
                    ((sets_30d as f64 / mav) * 0.5 * (1.0 - age as f64 / 28.0)).clamp(0.0, 1.0);
                (
                    MuscleMapEntry {
                        muscle,
                        hard_sets_7d: sets_7d,
                        hard_sets_30d: sets_30d,
                        last_trained,
                        days_since,
                        intensity,
                    },
                    1,
                )
            }
            _ => {
                let intensity = (sets_30d as f64 / mav * 0.25).min(1.0);
                (
                    MuscleMapEntry {
                        muscle,
                        hard_sets_7d: sets_7d,
                        hard_sets_30d: sets_30d,
                        last_trained,
                        days_since,
                        intensity,
                    },
                    2,
                )
            }
        };
        match mode {
            0 => volume.push(entry),
            1 => recovering.push(entry),
            _ => untrained.push(entry),
        }
    }
    MuscleMap {
        volume,
        recovering,
        untrained,
    }
}

// ---------- Estimated 1RM curves ----------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OneRmPoint {
    pub date: String,
    pub weight_kg: f64,
    pub reps: u32,
    pub epley_kg: Option<f64>,
    pub brzycki_kg: Option<f64>,
}

/// Per-exercise estimated-1RM curve: the best hard set of each session
/// (by Epley estimate), chronological. One point per session that lifts it.
pub fn one_rm_curve(sessions: &[Session], exercise_id: &str) -> Vec<OneRmPoint> {
    let mut sorted: Vec<&Session> = sessions.iter().collect();
    sorted.sort_by(|a, b| a.date.cmp(&b.date));
    let mut out = Vec::new();
    for s in sorted {
        let mut best: Option<(f64, f64, u32)> = None; // (epley, weight, reps)
        for b in &s.blocks {
            for e in &b.exercises {
                if e.exercise_id != exercise_id {
                    continue;
                }
                for set in &e.sets {
                    if !set.kind.is_hard_set() {
                        continue;
                    }
                    let (w, r) = (set.weight_kg.unwrap_or(0.0), set.reps.unwrap_or(0));
                    if w <= 0.0 || r == 0 {
                        continue;
                    }
                    let Some(est) = epley_1rm(w, r) else { continue };
                    if best.as_ref().is_none_or(|(be, _, _)| est > *be) {
                        best = Some((est, w, r));
                    }
                }
            }
        }
        if let Some((epley, w, r)) = best {
            out.push(OneRmPoint {
                date: s.date.clone(),
                weight_kg: w,
                reps: r,
                epley_kg: Some(epley),
                brzycki_kg: brzycki_1rm(w, r),
            });
        }
    }
    out
}

/// 1RM curves for every exercised exercise that has weighted hard sets.
pub fn all_one_rm_curves(sessions: &[Session]) -> BTreeMap<String, Vec<OneRmPoint>> {
    let mut ids: Vec<String> = Vec::new();
    for s in sessions {
        for b in &s.blocks {
            for e in &b.exercises {
                if !ids.contains(&e.exercise_id) {
                    ids.push(e.exercise_id.clone());
                }
            }
        }
    }
    ids.iter()
        .map(|id| (id.clone(), one_rm_curve(sessions, id)))
        .filter(|(_, pts)| !pts.is_empty())
        .collect()
}

// ---------- Structural balance ----------

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StructuralBalanceRow {
    pub pair: String,
    pub left_muscle: Muscle,
    pub right_muscle: Muscle,
    pub left_best_1rm_kg: f64,
    pub right_best_1rm_kg: f64,
    /// min/max of the two best estimated 1RMs (0 when either side is untrained).
    pub ratio: f64,
    pub balanced: bool,
    pub note: String,
}

/// Agonist/antagonist balance from best estimated 1RM per muscle
/// (Poliquin-style push/pull and extension/flexion ratios).
pub fn structural_balance(sessions: &[Session], catalog: &[Exercise]) -> Vec<StructuralBalanceRow> {
    let mut best: BTreeMap<Muscle, f64> = BTreeMap::new();
    for s in sessions {
        for b in &s.blocks {
            for e in &b.exercises {
                let Some(ex) = catalog.iter().find(|c| c.id == e.exercise_id) else {
                    continue;
                };
                for set in &e.sets {
                    if !set.kind.is_hard_set() {
                        continue;
                    }
                    let (w, r) = (set.weight_kg.unwrap_or(0.0), set.reps.unwrap_or(0));
                    if w <= 0.0 || r == 0 {
                        continue;
                    }
                    let Some(est) = epley_1rm(w, r) else { continue };
                    let cur = best.entry(ex.primary).or_insert(0.0);
                    if est > *cur {
                        *cur = est;
                    }
                }
            }
        }
    }
    let pairs: [(&str, Muscle, Muscle); 4] = [
        ("push / pull", Muscle::Chest, Muscle::Back),
        (
            "knee extension / flexion",
            Muscle::Quads,
            Muscle::Hamstrings,
        ),
        ("elbow flexion / extension", Muscle::Biceps, Muscle::Triceps),
        ("overhead press / row", Muscle::Shoulders, Muscle::Back),
    ];
    pairs
        .iter()
        .map(|(name, l, r)| {
            let lv = best.get(l).copied().unwrap_or(0.0);
            let rv = best.get(r).copied().unwrap_or(0.0);
            let ratio = if lv > 0.0 && rv > 0.0 {
                lv.min(rv) / lv.max(rv)
            } else {
                0.0
            };
            let balanced = ratio >= 0.8;
            let note = if lv <= 0.0 || rv <= 0.0 {
                "One side is untrained - log both sides to measure balance.".to_string()
            } else if balanced {
                "Balanced (weaker side within 20% of the stronger).".to_string()
            } else {
                format!(
                    "Imbalanced: weaker side is {:.0}% of the stronger - bring it up.",
                    ratio * 100.0
                )
            };
            StructuralBalanceRow {
                pair: name.to_string(),
                left_muscle: *l,
                right_muscle: *r,
                left_best_1rm_kg: lv,
                right_best_1rm_kg: rv,
                ratio,
                balanced,
                note,
            }
        })
        .collect()
}

// ---------- Body weight tracking ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyWeightEntry {
    /// YYYY-MM-DD
    pub date: String,
    pub weight_kg: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BodyWeightGoal {
    pub target_kg: f64,
    /// Positive magnitude, kg per week.
    pub weekly_rate_kg: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BodyWeightStats {
    pub count: usize,
    pub first_kg: Option<f64>,
    pub latest_kg: Option<f64>,
    pub latest_date: Option<String>,
    pub change_kg: Option<f64>,
    pub avg_weekly_change_kg: Option<f64>,
    pub min_kg: Option<f64>,
    pub max_kg: Option<f64>,
}

fn sorted_entries(entries: &[BodyWeightEntry]) -> Vec<BodyWeightEntry> {
    dedup_sorted(entries.to_vec(), |e| e.date.as_str())
}

pub fn body_weight_stats(entries: &[BodyWeightEntry]) -> BodyWeightStats {
    let v = sorted_entries(entries);
    if v.is_empty() {
        return BodyWeightStats {
            count: 0,
            first_kg: None,
            latest_kg: None,
            latest_date: None,
            change_kg: None,
            avg_weekly_change_kg: None,
            min_kg: None,
            max_kg: None,
        };
    }
    let first = &v[0];
    let last = v.last().unwrap_or(first);
    let change = last.weight_kg - first.weight_kg;
    let weeks = match (
        date_to_day_number(&first.date),
        date_to_day_number(&last.date),
    ) {
        (Some(a), Some(b)) if b > a => (b - a) as f64 / 7.0,
        _ => 0.0,
    };
    BodyWeightStats {
        count: v.len(),
        first_kg: Some(first.weight_kg),
        latest_kg: Some(last.weight_kg),
        latest_date: Some(last.date.clone()),
        change_kg: Some(change),
        avg_weekly_change_kg: if weeks > 0.0 {
            Some(change / weeks)
        } else {
            None
        },
        min_kg: Some(v.iter().map(|e| e.weight_kg).fold(f64::INFINITY, f64::min)),
        max_kg: Some(
            v.iter()
                .map(|e| e.weight_kg)
                .fold(f64::NEG_INFINITY, f64::max),
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BodyWeightPoint {
    pub date: String,
    pub weight_kg: f64,
    /// Planned weight on this date under the goal pacing (None without a goal).
    pub goal_kg: Option<f64>,
}

/// Body-weight chart data: each weigh-in plus, with a goal, the planned
/// weight for that date pacing linearly from the first weigh-in to the
/// target at the goal weekly rate.
pub fn body_weight_chart(
    entries: &[BodyWeightEntry],
    goal: Option<BodyWeightGoal>,
) -> Vec<BodyWeightPoint> {
    let v = sorted_entries(entries);
    let Some(first) = v.first() else {
        return Vec::new();
    };
    let first_n = date_to_day_number(&first.date);
    let goal_kg_at = |date: &str| -> Option<f64> {
        let goal = goal?;
        let (start_n, n) = (first_n?, date_to_day_number(date)?);
        let total_change = goal.target_kg - first.weight_kg;
        if goal.weekly_rate_kg <= 0.0 || total_change.abs() < f64::EPSILON {
            return Some(if (n - start_n) >= 0 {
                goal.target_kg
            } else {
                first.weight_kg
            });
        }
        let days_needed = total_change.abs() / goal.weekly_rate_kg * 7.0;
        let elapsed = (n - start_n).max(0) as f64;
        let frac = (elapsed / days_needed).min(1.0);
        Some(first.weight_kg + total_change * frac)
    };
    v.iter()
        .map(|e| BodyWeightPoint {
            date: e.date.clone(),
            weight_kg: e.weight_kg,
            goal_kg: goal_kg_at(&e.date),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::seed_catalog;
    use xh_model::model::{ExecutionMode, Session, WorkoutSet};

    fn session(id: &str, date: &str, ex: &str, sets: Vec<WorkoutSet>) -> Session {
        let mut s = Session::new(id, ex, date);
        let b = s.add_block("Main", ExecutionMode::Sequential);
        s.add_exercise(b, ex, ex, sets);
        s
    }

    #[test]
    fn heatmap_and_muscle_map_modes() {
        let cat = seed_catalog();
        let sessions = vec![
            session(
                "a",
                "2026-12-30",
                "bench-press",
                vec![WorkoutSet::working(80.0, 8); 3],
            ),
            session(
                "b",
                "2026-12-18",
                "squat",
                vec![WorkoutSet::working(100.0, 5); 2],
            ),
        ];
        let activities = vec![DayActivity {
            date: "2026-12-30".to_string(),
            move_kcal: 650.0,
            exercise_min: 35.0,
            stand_hours: 12.0,
            steps: 9000,
        }];
        let heat = year_heatmap(&activities, &sessions, "2026-12-30");
        assert_eq!(heat.len(), 365);
        assert_eq!(heat.last().expect("last").date, "2026-12-30");
        assert_eq!(heat.last().expect("last").level, 4);
        assert_eq!(heat[heat.len() - 2].level, 0);
        assert_eq!(
            year_heatmap(&activities, &sessions, "bogus"),
            [] as [crate::progress::HeatCell; 0]
        );

        let map = muscle_map(&sessions, &cat, "2026-12-30");
        let vol: Vec<Muscle> = map.volume.iter().map(|e| e.muscle).collect();
        let rec: Vec<Muscle> = map.recovering.iter().map(|e| e.muscle).collect();
        let untr: Vec<Muscle> = map.untrained.iter().map(|e| e.muscle).collect();
        assert!(vol.contains(&Muscle::Chest), "chest trained today: {vol:?}");
        assert!(
            rec.contains(&Muscle::Quads),
            "quads 12 days ago recovering: {rec:?}"
        );
        assert!(
            untr.contains(&Muscle::Back),
            "back never trained untrained: {untr:?}"
        );
        let chest = map
            .volume
            .iter()
            .find(|e| e.muscle == Muscle::Chest)
            .expect("chest entry");
        assert_eq!(chest.hard_sets_7d, 3);
        assert_eq!(chest.days_since, Some(0));
        // Partition covers every landmark muscle exactly once.
        assert_eq!(
            vol.len() + rec.len() + untr.len(),
            crate::engine::all_landmarks().len()
        );
    }

    #[test]
    fn one_rm_curve_and_structural_balance() {
        let cat = seed_catalog();
        let sessions = vec![
            session(
                "a",
                "2026-12-01",
                "bench-press",
                vec![WorkoutSet::working(80.0, 8)],
            ),
            session(
                "b",
                "2026-12-08",
                "bench-press",
                vec![WorkoutSet::working(85.0, 8)],
            ),
            session(
                "c",
                "2026-12-15",
                "bench-press",
                vec![WorkoutSet::working(82.5, 10)],
            ),
        ];
        let curve = one_rm_curve(&sessions, "bench-press");
        assert_eq!(curve.len(), 3);
        assert!(
            (curve[2].epley_kg.unwrap() - 110.0).abs() < 0.01,
            "{:?}",
            curve[2]
        );
        assert!(curve[2].brzycki_kg.unwrap() > curve[2].weight_kg);
        assert_eq!(
            one_rm_curve(&sessions, "squat"),
            [] as [crate::progress::OneRmPoint; 0]
        );
        let all = all_one_rm_curves(&sessions);
        assert!(all.contains_key("bench-press"));

        let rows = structural_balance(&sessions, &cat);
        let push_pull = rows
            .iter()
            .find(|r| r.left_muscle == Muscle::Chest)
            .expect("pair");
        assert!(push_pull.left_best_1rm_kg > 0.0);
        assert_eq!(push_pull.right_best_1rm_kg, 0.0); // back untrained
        assert!(!push_pull.balanced);
        assert_eq!(push_pull.ratio, 0.0);
    }

    #[test]
    fn body_weight_stats_and_goal_chart() {
        let entries = vec![
            BodyWeightEntry {
                date: "2026-12-01".into(),
                weight_kg: 90.0,
                note: String::new(),
            },
            BodyWeightEntry {
                date: "2026-12-15".into(),
                weight_kg: 89.0,
                note: String::new(),
            },
            BodyWeightEntry {
                date: "2026-12-29".into(),
                weight_kg: 88.0,
                note: "check-in".into(),
            },
        ];
        let stats = body_weight_stats(&entries);
        assert_eq!(stats.count, 3);
        assert_eq!(stats.change_kg, Some(-2.0));
        assert_eq!(stats.avg_weekly_change_kg, Some(-0.5));
        assert_eq!(stats.min_kg, Some(88.0));
        assert_eq!(stats.max_kg, Some(90.0));

        // 90 -> 84 at 0.5kg/week = 84 days; Dec 29 is 28 days in: 90 - 6*(28/84) = 88 planned... goal line starts at first weigh-in.
        let goal = BodyWeightGoal {
            target_kg: 84.0,
            weekly_rate_kg: 0.5,
        };
        let chart = body_weight_chart(&entries, Some(goal));
        assert_eq!(chart.len(), 3);
        assert_eq!(chart[0].goal_kg, Some(90.0));
        assert!(
            (chart[2].goal_kg.expect("goal") - 88.0).abs() < 0.01,
            "{:?}",
            chart[2]
        );
        let no_goal = body_weight_chart(&entries, None);
        assert!(no_goal.iter().all(|p| p.goal_kg.is_none()));
        assert_eq!(
            body_weight_chart(&[], Some(goal)),
            [] as [crate::progress::BodyWeightPoint; 0]
        );
        assert_eq!(body_weight_stats(&[]).count, 0);
    }
}
