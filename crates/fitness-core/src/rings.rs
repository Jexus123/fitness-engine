use crate::model::date_to_day_number;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RingGoals {
    pub move_kcal: f64,
    pub exercise_min: f64,
    pub stand_hours: f64,
}

impl Default for RingGoals {
    fn default() -> Self {
        RingGoals { move_kcal: 600.0, exercise_min: 30.0, stand_hours: 12.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DayActivity {
    pub date: String,
    #[serde(default)]
    pub move_kcal: f64,
    #[serde(default)]
    pub exercise_min: f64,
    #[serde(default)]
    pub stand_hours: f64,
    #[serde(default)]
    pub steps: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rings {
    pub date: String,
    pub move_frac: f64,
    pub exercise_frac: f64,
    pub stand_frac: f64,
    pub move_closed: bool,
    pub exercise_closed: bool,
    pub stand_closed: bool,
    pub all_closed: bool,
}

pub fn compute_rings(day: &DayActivity, goals: RingGoals) -> Rings {
    let frac = |v: f64, g: f64| if g > 0.0 { v / g } else { 0.0 };
    let mf = frac(day.move_kcal, goals.move_kcal);
    let ef = frac(day.exercise_min, goals.exercise_min);
    let sf = frac(day.stand_hours, goals.stand_hours);
    Rings {
        date: day.date.clone(),
        move_frac: mf,
        exercise_frac: ef,
        stand_frac: sf,
        move_closed: mf >= 1.0,
        exercise_closed: ef >= 1.0,
        stand_closed: sf >= 1.0,
        all_closed: mf >= 1.0 && ef >= 1.0 && sf >= 1.0,
    }
}

fn sorted_days(days: &[DayActivity]) -> Vec<DayActivity> {
    let mut v: Vec<DayActivity> = days.to_vec();
    v.sort_by(|a, b| a.date.cmp(&b.date));
    v.dedup_by(|a, b| {
        if a.date == b.date {
            true
        } else {
            false
        }
    });
    v
}

/// Current streak of consecutive days (ending at the latest recorded day)
/// on which all three rings were closed.
pub fn current_streak(days: &[DayActivity], goals: RingGoals) -> u32 {
    let v = sorted_days(days);
    let mut streak = 0u32;
    let mut expected: Option<i64> = None;
    for day in v.iter().rev() {
        let Some(n) = date_to_day_number(&day.date) else {
            break;
        };
        if let Some(exp) = expected {
            if n != exp {
                break;
            }
        }
        if !compute_rings(day, goals).all_closed {
            break;
        }
        streak += 1;
        expected = Some(n - 1);
    }
    streak
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Trend {
    pub metric: String,
    pub recent_avg: f64,
    pub prior_avg: f64,
    pub pct_change: f64,
}

/// Apple Fitness-style trends: average of the last 12 weeks versus the
/// previous 12 weeks, per metric (move kcal, exercise minutes, steps).
pub fn trend_comparison(days: &[DayActivity]) -> Vec<Trend> {
    let v = sorted_days(days);
    let Some(last) = v.last().and_then(|d| date_to_day_number(&d.date)) else {
        return Vec::new();
    };
    let recent_start = last - 83;
    let prior_start = last - 167;
    let metric = |d: &DayActivity, name: &str| -> f64 {
        match name {
            "move_kcal" => d.move_kcal,
            "exercise_min" => d.exercise_min,
            "steps" => d.steps as f64,
            _ => d.stand_hours,
        }
    };
    ["move_kcal", "exercise_min", "steps", "stand_hours"]
        .iter()
        .map(|&name| {
            let avg = |lo: i64, hi: i64| -> f64 {
                let vals: Vec<f64> = v
                    .iter()
                    .filter(|d| {
                        date_to_day_number(&d.date).map(|n| n >= lo && n <= hi).unwrap_or(false)
                    })
                    .map(|d| metric(d, name))
                    .collect();
                if vals.is_empty() {
                    0.0
                } else {
                    vals.iter().sum::<f64>() / vals.len() as f64
                }
            };
            let recent_avg = avg(recent_start, last);
            let prior_avg = avg(prior_start, recent_start - 1);
            let pct_change = if prior_avg > 0.0 {
                (recent_avg - prior_avg) / prior_avg * 100.0
            } else {
                0.0
            };
            Trend { metric: name.to_string(), recent_avg, prior_avg, pct_change }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Award {
    pub id: String,
    pub title: String,
    pub detail: String,
}

pub fn evaluate_awards(days: &[DayActivity], goals: RingGoals, total_workouts: u32, total_prs: u32) -> Vec<Award> {
    let mut out = Vec::new();
    let push = |out: &mut Vec<Award>, cond: bool, id: &str, title: &str, detail: &str| {
        if cond {
            out.push(Award { id: id.to_string(), title: title.to_string(), detail: detail.to_string() });
        }
    };
    push(&mut out, total_workouts >= 1, "first_workout", "First Workout", "Log your first completed session.");
    push(&mut out, total_workouts >= 10, "ten_workouts", "Ten Workouts", "Complete 10 sessions.");
    push(&mut out, total_workouts >= 100, "hundred_workouts", "Century Club", "Complete 100 sessions.");
    push(&mut out, total_prs >= 1, "first_pr", "New Personal Record", "Beat a previous best lift.");
    push(&mut out, total_prs >= 25, "pr_25", "PR Machine", "Set 25 personal records.");
    let closed_days = days.iter().filter(|d| compute_rings(d, goals).all_closed).count() as u32;
    push(&mut out, closed_days >= 1, "close_rings", "Close Your Rings", "Close all three rings in a day.");
    push(&mut out, closed_days >= 7, "perfect_week", "Perfect Week", "Close all three rings on 7 days.");
    push(&mut out, closed_days >= 30, "perfect_month", "Perfect Month", "Close all three rings on 30 days.");
    let streak = current_streak(days, goals);
    push(&mut out, streak >= 7, "streak_7", "7-Day Streak", "Close your rings 7 days in a row.");
    push(&mut out, streak >= 30, "streak_30", "30-Day Streak", "Close your rings 30 days in a row.");
    let total_steps: u64 = days.iter().map(|d| d.steps as u64).sum();
    push(&mut out, total_steps >= 100_000, "steps_100k", "100K Steps", "Walk 100,000 steps in total.");
    let total_move: f64 = days.iter().map(|d| d.move_kcal).sum();
    push(&mut out, total_move >= 10_000.0, "move_10k", "10K Move Calories", "Burn 10,000 move calories in total.");
    out
}

/// Rough session energy estimate (kcal) from duration and METs at a body weight.
pub fn kcal_estimate(duration_min: f64, mets: f64, body_weight_kg: f64) -> f64 {
    mets * 3.5 * body_weight_kg / 200.0 * duration_min
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(date: &str, move_kcal: f64, ex: f64, stand: f64, steps: u32) -> DayActivity {
        DayActivity { date: date.to_string(), move_kcal, exercise_min: ex, stand_hours: stand, steps }
    }

    #[test]
    fn rings_close_logic() {
        let goals = RingGoals::default();
        let r = compute_rings(&day("2026-12-30", 650.0, 35.0, 12.0, 9000), goals);
        assert!(r.all_closed);
        assert!(r.move_frac > 1.0);
        let r2 = compute_rings(&day("2026-12-30", 300.0, 35.0, 12.0, 9000), goals);
        assert!(!r2.all_closed && !r2.move_closed);
    }

    #[test]
    fn streak_and_awards() {
        let goals = RingGoals::default();
        let days = vec![
            day("2026-12-28", 700.0, 40.0, 13.0, 11000),
            day("2026-12-29", 700.0, 40.0, 13.0, 12000),
            day("2026-12-30", 700.0, 40.0, 13.0, 13000),
        ];
        assert_eq!(current_streak(&days, goals), 3);
        let awards = evaluate_awards(&days, goals, 12, 3);
        let ids: Vec<&str> = awards.iter().map(|a| a.id.as_str()).collect();
        assert!(ids.contains(&"close_rings"));
        assert!(ids.contains(&"ten_workouts"));
        assert!(ids.contains(&"first_pr"));
    }

    #[test]
    fn trends_compare_windows() {
        let mut days = Vec::new();
        for i in 0..7 {
            days.push(day(&format!("2026-09-{:02}", 21 + i), 300.0, 10.0, 6.0, 4000));
        }
        for i in 0..7 {
            days.push(day(&format!("2026-12-{:02}", 20 + i), 600.0, 30.0, 12.0, 9000));
        }
        let trends = trend_comparison(&days);
        let mv = trends.iter().find(|t| t.metric == "move_kcal").expect("move trend");
        assert!((mv.recent_avg - 600.0).abs() < f64::EPSILON);
        assert!((mv.prior_avg - 300.0).abs() < f64::EPSILON);
        assert!((mv.pct_change - 100.0).abs() < 0.01);
    }

    #[test]
    fn kcal_formula() {
        // 60 min at 6 METs, 75 kg -> 472.5 kcal
        assert!((kcal_estimate(60.0, 6.0, 75.0) - 472.5).abs() < 0.5);
    }
}
