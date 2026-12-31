use xh_model::model::{date_to_day_number, date_weekday, day_number_to_date};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RingGoals {
    pub move_kcal: f64,
    pub exercise_min: f64,
    pub stand_hours: f64,
}

impl Default for RingGoals {
    fn default() -> Self {
        RingGoals {
            move_kcal: 600.0,
            exercise_min: 30.0,
            stand_hours: 12.0,
        }
    }
}

impl RingGoals {
    pub fn validate(&self) -> Result<(), String> {
        for (name, v) in [
            ("move_kcal", self.move_kcal),
            ("exercise_min", self.exercise_min),
            ("stand_hours", self.stand_hours),
        ] {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("{} must be a finite number >= 0", name));
            }
        }
        Ok(())
    }
}

/// Per-user ring goals with optional day-of-week overrides (Monday = 1 ..
/// Sunday = 7, the same numbering as `date_weekday`). Stored per profile
/// by the server; `RingGoals::default()` is only the new-user starting
/// point, never a hard-coded override for a user who has set their own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeeklyRingGoals {
    pub base: RingGoals,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub by_weekday: BTreeMap<u8, RingGoals>,
}

impl Default for WeeklyRingGoals {
    fn default() -> Self {
        WeeklyRingGoals {
            base: RingGoals::default(),
            by_weekday: BTreeMap::new(),
        }
    }
}

impl WeeklyRingGoals {
    pub fn new(base: RingGoals) -> Self {
        WeeklyRingGoals {
            base,
            by_weekday: BTreeMap::new(),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        self.base.validate()?;
        for (weekday, goals) in &self.by_weekday {
            if !(1..=7).contains(weekday) {
                return Err("by_weekday keys must be 1 (Mon) ..= 7 (Sun)".into());
            }
            goals.validate()?;
        }
        Ok(())
    }
    pub fn for_weekday(&self, weekday: u8) -> RingGoals {
        self.by_weekday.get(&weekday).copied().unwrap_or(self.base)
    }
    pub fn for_date(&self, date: &str) -> RingGoals {
        match date_weekday(date) {
            Some(wd) => self.for_weekday(wd),
            None => self.base,
        }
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
    v.dedup_by(|a, b| if a.date == b.date { true } else { false });
    v
}

/// Current streak of consecutive closed days as of `as_of` (YYYY-MM-DD).
/// Today may still be open: if today is not closed yet but yesterday is,
/// the streak counts back from yesterday. If the latest closed day is
/// before yesterday the streak is over (0) — an old streak never shows
/// as current again. Returns 0 when `as_of` is not a valid date.
pub fn current_streak_as_of(days: &[DayActivity], goals: RingGoals, as_of: &str) -> u32 {
    streak_from_closed(&closed_day_numbers(days, &|_d| goals), as_of, None)
}

pub fn current_streak_scheduled_as_of(
    days: &[DayActivity],
    weekly: &WeeklyRingGoals,
    as_of: &str,
) -> u32 {
    let closed = closed_day_numbers(days, &|d| weekly.for_date(&d.date));
    streak_from_closed(&closed, as_of, None)
}

/// Current streak ending at the latest recorded day (legacy entry point used
/// by callers without a clock reference).
pub fn current_streak(days: &[DayActivity], goals: RingGoals) -> u32 {
    let v = sorted_days(days);
    match v.last().map(|d| d.date.clone()) {
        Some(latest) => current_streak_as_of(days, goals, &latest),
        None => 0,
    }
}

fn closed_day_numbers(
    days: &[DayActivity],
    goals_for: &dyn Fn(&DayActivity) -> RingGoals,
) -> BTreeSet<i64> {
    days.iter()
        .filter(|d| compute_rings(d, goals_for(d)).all_closed)
        .filter_map(|d| date_to_day_number(&d.date))
        .collect()
}

fn streak_from_closed(closed: &BTreeSet<i64>, as_of: &str, _unused: Option<()>) -> u32 {
    let Some(today) = date_to_day_number(as_of) else {
        return 0;
    };
    let start = if closed.contains(&today) {
        today
    } else if closed.contains(&(today - 1)) {
        today - 1
    } else {
        return 0;
    };
    let mut streak = 0u32;
    let mut n = start;
    while closed.contains(&n) {
        streak += 1;
        n -= 1;
    }
    streak
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Trend {
    pub metric: String,
    pub recent_avg: f64,
    pub prior_avg: f64,
    pub pct_change: f64,
    /// "up" / "down" / "flat" arrow for the recent vs prior comparison.
    pub direction: String,
    /// Calendar-day window sizes the averages were taken over.
    pub recent_days: usize,
    pub prior_days: usize,
}

/// Apple Fitness-style trends: the average over the last 90 calendar days
/// vs the average over the prior 365 calendar days, ending at the latest
/// recorded day. Averages are over calendar days once the user has data:
/// unlogged days count 0, they are not skipped.
pub fn trend_comparison(days: &[DayActivity]) -> Vec<Trend> {
    let sorted = sorted_days(days);
    let Some(latest) = sorted.last().and_then(|d| date_to_day_number(&d.date)) else {
        return Vec::new();
    };
    let recent_start = latest - 89;
    let prior_start = recent_start - 365;
    let make = |metric: &str, pick: &dyn Fn(&DayActivity) -> f64| {
        let (mut rs, mut ps) = (0.0f64, 0.0f64);
        for d in &sorted {
            let Some(n) = date_to_day_number(&d.date) else {
                continue;
            };
            if (recent_start..=latest).contains(&n) {
                rs += pick(d);
            } else if (prior_start..recent_start).contains(&n) {
                ps += pick(d);
            }
        }
        let recent_avg = rs / 90.0;
        let prior_avg = ps / 365.0;
        let pct_change = if prior_avg.abs() > f64::EPSILON {
            (recent_avg - prior_avg) / prior_avg.abs() * 100.0
        } else {
            0.0
        };
        let direction = if recent_avg > prior_avg + f64::EPSILON {
            "up".to_string()
        } else if recent_avg < prior_avg - f64::EPSILON {
            "down".to_string()
        } else {
            "flat".to_string()
        };
        Trend {
            metric: metric.into(),
            recent_avg,
            prior_avg,
            pct_change,
            direction,
            recent_days: 90,
            prior_days: 365,
        }
    };
    vec![
        make("move_kcal", &|d| d.move_kcal),
        make("exercise_min", &|d| d.exercise_min),
        make("stand_hours", &|d| d.stand_hours),
        make("steps", &|d| d.steps as f64),
    ]
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Award {
    pub id: String,
    pub title: String,
    pub detail: String,
}

pub fn evaluate_awards(
    days: &[DayActivity],
    goals: RingGoals,
    total_workouts: u32,
    total_prs: u32,
) -> Vec<Award> {
    evaluate_awards_with(days, &|_| goals, total_workouts, total_prs)
}

pub fn evaluate_awards_scheduled(
    days: &[DayActivity],
    weekly: &WeeklyRingGoals,
    total_workouts: u32,
    total_prs: u32,
) -> Vec<Award> {
    evaluate_awards_with(
        days,
        &|d| weekly.for_date(&d.date),
        total_workouts,
        total_prs,
    )
}

fn evaluate_awards_with(
    days: &[DayActivity],
    goals_for: &dyn Fn(&DayActivity) -> RingGoals,
    total_workouts: u32,
    total_prs: u32,
) -> Vec<Award> {
    let mut out = Vec::new();
    let push = |out: &mut Vec<Award>, cond: bool, id: &str, title: &str, detail: &str| {
        if cond {
            out.push(Award {
                id: id.to_string(),
                title: title.to_string(),
                detail: detail.to_string(),
            });
        }
    };
    push(
        &mut out,
        total_workouts >= 1,
        "first_workout",
        "First Workout",
        "Log your first completed session.",
    );
    push(
        &mut out,
        total_workouts >= 10,
        "ten_workouts",
        "Ten Workouts",
        "Complete 10 sessions.",
    );
    push(
        &mut out,
        total_workouts >= 100,
        "hundred_workouts",
        "Century Club",
        "Complete 100 sessions.",
    );
    push(
        &mut out,
        total_prs >= 1,
        "first_pr",
        "New Personal Record",
        "Beat a previous best lift.",
    );
    push(
        &mut out,
        total_prs >= 25,
        "pr_25",
        "PR Machine",
        "Set 25 personal records.",
    );
    let closed = closed_day_numbers(days, goals_for);
    let closed_days = closed.len() as u32;
    push(
        &mut out,
        closed_days >= 1,
        "close_rings",
        "Close Your Rings",
        "Close all three rings in a day.",
    );
    push(
        &mut out,
        has_perfect_week(&closed),
        "perfect_week",
        "Perfect Week",
        "Close all three rings every day of one Mon-Sun week.",
    );
    if let Some((y, m)) = perfect_month(&closed) {
        let detail = format!("Close all three rings every day of {:04}-{:02}.", y, m);
        push(&mut out, true, "perfect_month", "Perfect Month", &detail);
    }
    let streak = match days
        .iter()
        .filter_map(|d| date_to_day_number(&d.date))
        .max()
    {
        Some(n) => streak_from_closed(&closed, &day_number_to_date(n), None),
        None => 0,
    };
    push(
        &mut out,
        streak >= 7,
        "streak_7",
        "7-Day Streak",
        "Close your rings 7 days in a row.",
    );
    push(
        &mut out,
        streak >= 30,
        "streak_30",
        "30-Day Streak",
        "Close your rings 30 days in a row.",
    );
    let total_steps: u64 = days.iter().map(|d| d.steps as u64).sum();
    push(
        &mut out,
        total_steps >= 100_000,
        "steps_100k",
        "100K Steps",
        "Walk 100,000 steps in total.",
    );
    let total_move: f64 = days.iter().map(|d| d.move_kcal).sum();
    push(
        &mut out,
        total_move >= 10_000.0,
        "move_10k",
        "10K Move Calories",
        "Burn 10,000 move calories in total.",
    );
    out
}

/// True when some Monday-Sunday week has all 7 days in `closed`.
fn has_perfect_week(closed: &BTreeSet<i64>) -> bool {
    closed.iter().any(|&n| {
        let wd = date_weekday(&day_number_to_date(n)).unwrap_or(1);
        let monday = n - (wd as i64 - 1);
        (0..7).all(|i| closed.contains(&(monday + i)))
    })
}

/// The first (year, month) whose every calendar day is in `closed`, if any.
fn perfect_month(closed: &BTreeSet<i64>) -> Option<(i64, i64)> {
    let mut months: BTreeSet<(i64, i64)> = BTreeSet::new();
    for &n in closed {
        let date = day_number_to_date(n);
        months.insert((date[0..4].parse().ok()?, date[5..7].parse().ok()?));
    }
    for (y, m) in months {
        let first = date_to_day_number(&format!("{:04}-{:02}-01", y, m))?;
        let next = if m == 12 {
            date_to_day_number(&format!("{:04}-01-01", y + 1))?
        } else {
            date_to_day_number(&format!("{:04}-{:02}-01", y, m + 1))?
        };
        if (first..next).all(|n| closed.contains(&n)) {
            return Some((y, m));
        }
    }
    None
}

/// Gross session energy estimate (kcal) from duration and METs at a body
/// weight: MET * 3.5 * kg / 200 * minutes. This includes resting energy;
/// the Move ring uses `active_kcal_estimate` below, never the gross figure.
pub fn kcal_estimate(duration_min: f64, mets: f64, body_weight_kg: f64) -> f64 {
    mets * 3.5 * body_weight_kg / 200.0 * duration_min
}

/// Active energy estimate (kcal): (MET - 1) * 3.5 * kg / 200 * minutes —
/// the resting component removed, which is what the Move ring counts.
/// Example: 60 min at 6 MET, 75 kg => gross 472.5, active 393.75.
/// The 3.5 mL/kg/min resting-VO2 convention can overestimate resting VO2
/// by roughly 15-20% for some people.
pub fn active_kcal_estimate(duration_min: f64, mets: f64, body_weight_kg: f64) -> f64 {
    (mets - 1.0).max(0.0) * 3.5 * body_weight_kg / 200.0 * duration_min
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(date: &str, move_kcal: f64, ex: f64, stand: f64, steps: u32) -> DayActivity {
        DayActivity {
            date: date.to_string(),
            move_kcal,
            exercise_min: ex,
            stand_hours: stand,
            steps,
        }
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
    fn trends_are_calendar_day_90_vs_365() {
        // 9 logged days at 900 kcal inside the 90-day window must average
        // 90 kcal/day over calendar days (missing days count 0), not 900.
        let base = date_to_day_number("2026-12-26").unwrap();
        let mut days = Vec::new();
        for i in 0..9 {
            days.push(day(
                &day_number_to_date(base - 8 + i),
                900.0,
                30.0,
                12.0,
                9000,
            ));
        }
        // Prior window: one day at 365.0 exactly 100 days before the window
        // start lands in the prior 365 -> prior_avg = 365/365 = 1.0.
        let recent_start = base - 89;
        days.push(day(
            &day_number_to_date(recent_start - 100),
            365.0,
            0.0,
            0.0,
            0,
        ));
        let trends = trend_comparison(&days);
        let mv = trends
            .iter()
            .find(|t| t.metric == "move_kcal")
            .expect("move trend");
        assert_eq!(mv.recent_days, 90);
        assert_eq!(mv.prior_days, 365);
        assert!(
            (mv.recent_avg - 90.0).abs() < 1e-9,
            "recent {}",
            mv.recent_avg
        );
        assert!((mv.prior_avg - 1.0).abs() < 1e-9, "prior {}", mv.prior_avg);
        assert_eq!(mv.direction, "up");
    }

    #[test]
    fn streak_as_of_today_open_and_expired() {
        let goals = RingGoals::default();
        let days = vec![
            day("2026-12-28", 700.0, 40.0, 13.0, 11000),
            day("2026-12-29", 700.0, 40.0, 13.0, 12000),
            day("2026-12-30", 700.0, 40.0, 13.0, 13000),
        ];
        assert_eq!(current_streak_as_of(&days, goals, "2026-12-30"), 3);
        // Today (31st) not closed yet -> counts back from yesterday.
        assert_eq!(current_streak_as_of(&days, goals, "2026-12-31"), 3);
        // Latest closed day now before yesterday -> streak is over.
        assert_eq!(current_streak_as_of(&days, goals, "2027-01-01"), 0);
        assert_eq!(current_streak_as_of(&days, goals, "2027-06-01"), 0);
    }

    #[test]
    fn perfect_week_needs_full_mon_sun_and_perfect_month_full_calendar_month() {
        let goals = RingGoals::default();
        let closed = |date: &str| day(date, 700.0, 40.0, 13.0, 11000);
        // 28-30 Dec 2026 (Mon-Wed) only: 3 closed days, no Perfect Week.
        let few = vec![
            closed("2026-12-28"),
            closed("2026-12-29"),
            closed("2026-12-30"),
        ];
        let ids: Vec<String> = evaluate_awards(&few, goals, 0, 0)
            .iter()
            .map(|a| a.id.clone())
            .collect();
        assert!(!ids.contains(&"perfect_week".to_string()), "{:?}", ids);
        // Mon 21 - Sun 27 Dec 2026 all closed -> Perfect Week.
        let week: Vec<_> = (21..=27)
            .map(|d| closed(&format!("2026-12-{:02}", d)))
            .collect();
        let ids: Vec<String> = evaluate_awards(&week, goals, 0, 0)
            .iter()
            .map(|a| a.id.clone())
            .collect();
        assert!(ids.contains(&"perfect_week".to_string()), "{:?}", ids);
        // Feb 2027 has 28 days: all closed -> Perfect Month; one missing -> not.
        let feb_first = date_to_day_number("2027-02-01").unwrap();
        let feb: Vec<_> = (0..28)
            .map(|i| closed(&day_number_to_date(feb_first + i)))
            .collect();
        let ids: Vec<String> = evaluate_awards(&feb, goals, 0, 0)
            .iter()
            .map(|a| a.id.clone())
            .collect();
        assert!(ids.contains(&"perfect_month".to_string()), "{:?}", ids);
        let feb_hole: Vec<_> = feb
            .iter()
            .filter(|d| d.date != "2027-02-14")
            .cloned()
            .collect();
        let ids: Vec<String> = evaluate_awards(&feb_hole, goals, 0, 0)
            .iter()
            .map(|a| a.id.clone())
            .collect();
        assert!(!ids.contains(&"perfect_month".to_string()), "{:?}", ids);
    }

    #[test]
    fn weekly_goals_schedule_by_weekday() {
        // 2026-12-27 is a Sunday; a lower Sunday goal applies only then.
        let mut w = WeeklyRingGoals::default();
        w.by_weekday.insert(
            7,
            RingGoals {
                move_kcal: 200.0,
                exercise_min: 10.0,
                stand_hours: 8.0,
            },
        );
        assert_eq!(w.for_date("2026-12-27").move_kcal, 200.0);
        assert_eq!(w.for_date("2026-12-28").move_kcal, 600.0);
        assert!(w.validate().is_ok());
        w.by_weekday.insert(9, RingGoals::default());
        assert!(w.validate().is_err());
    }

    #[test]
    fn kcal_formula() {
        // 60 min at 6 METs, 75 kg -> gross 472.5, active (Move ring) 393.75
        assert!((kcal_estimate(60.0, 6.0, 75.0) - 472.5).abs() < 0.5);
        assert!((active_kcal_estimate(60.0, 6.0, 75.0) - 393.75).abs() < 0.5);
        assert_eq!(active_kcal_estimate(60.0, 1.0, 75.0), 0.0);
    }
}
