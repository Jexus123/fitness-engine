use crate::model::{Muscle, Session};
use serde::Serialize;
use std::collections::BTreeMap;

/// Epley estimated one-rep max.
pub fn epley_1rm(weight_kg: f64, reps: u32) -> f64 {
    if reps <= 1 {
        return weight_kg;
    }
    weight_kg * (1.0 + reps as f64 / 30.0)
}

/// Brzycki estimated one-rep max.
pub fn brzycki_1rm(weight_kg: f64, reps: u32) -> f64 {
    if reps <= 1 {
        return weight_kg;
    }
    weight_kg / (1.0278 - 0.0278 * reps as f64).max(0.05)
}

pub fn plate_calculator(target_kg: f64, bar_kg: f64) -> Result<Vec<(f64, f64)>, String> {
    plate_calculator_unit(target_kg, bar_kg, &[25.0, 20.0, 15.0, 10.0, 5.0, 2.5, 1.25, 0.5])
}

/// Plates per side for a target load. Returns (plate_kg, count_per_side)
/// pairs, largest first. Errors when the load is below the bar or cannot
/// be made exactly with standard plates.
pub fn plate_calculator_unit(target_kg: f64, bar_kg: f64, plates: &[f64]) -> Result<Vec<(f64, f64)>, String> {
    if target_kg < bar_kg {
        return Err(format!("target {:.2}kg is below the {:.2}kg bar", target_kg, bar_kg));
    }
    let mut remaining = (target_kg - bar_kg) / 2.0;
    let mut out: Vec<(f64, f64)> = Vec::new();
    for &p in plates {
        if p <= 0.0 {
            continue;
        }
        let count = (remaining / p).floor();
        if count >= 1.0 {
            out.push((p, count));
            remaining -= count * p;
        }
    }
    if remaining.abs() > 0.005 {
        return Err(format!("cannot load {:.2}kg exactly; {:.2}kg per side left over", target_kg, remaining));
    }
    Ok(out)
}

/// Warm-up percentages of a working weight (Treening-style generator).
pub fn warmup_sets(working_weight_kg: f64) -> Vec<(u32, f64)> {
    [40u32, 60, 75, 90]
        .iter()
        .map(|&pct| (pct, (working_weight_kg * pct as f64 / 100.0 * 2.0).round() / 2.0))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PrRecord {
    pub exercise_id: String,
    pub exercise_name: String,
    pub kind: String,
    pub previous: f64,
    pub best: f64,
}

fn bests_for(sessions: &[Session]) -> BTreeMap<String, (f64, f64, f64)> {
    // exercise_id -> (max weight, max estimated 1RM, max set tonnage)
    let mut map: BTreeMap<String, (f64, f64, f64)> = BTreeMap::new();
    for s in sessions {
        for b in &s.blocks {
            for e in &b.exercises {
                for set in &e.sets {
                    if !set.kind.is_hard_set() {
                        continue;
                    }
                    let w = set.weight_kg.unwrap_or(0.0);
                    let reps = set.reps.unwrap_or(0);
                    let est = epley_1rm(w, reps);
                    let ton = set.tonnage();
                    let entry = map.entry(e.exercise_id.clone()).or_insert((0.0, 0.0, 0.0));
                    if w > entry.0 {
                        entry.0 = w;
                    }
                    if est > entry.1 {
                        entry.1 = est;
                    }
                    if ton > entry.2 {
                        entry.2 = ton;
                    }
                }
            }
        }
    }
    map
}

/// Personal records in `candidate` that beat every previous session.
/// First-ever performances are not reported as PRs (avoids spam).
pub fn detect_prs(previous_sessions: &[Session], candidate: &Session) -> Vec<PrRecord> {
    let prev = bests_for(previous_sessions);
    let mut out = Vec::new();
    for b in &candidate.blocks {
        for e in &b.exercises {
            let Some(&(pw, pe, pt)) = prev.get(&e.exercise_id) else {
                continue;
            };
            if pw <= 0.0 {
                continue;
            }
            for set in &e.sets {
                if !set.kind.is_hard_set() {
                    continue;
                }
                let w = set.weight_kg.unwrap_or(0.0);
                let reps = set.reps.unwrap_or(0);
                let est = epley_1rm(w, reps);
                if w > pw {
                    out.push(PrRecord { exercise_id: e.exercise_id.clone(), exercise_name: e.name.clone(), kind: "weight".into(), previous: pw, best: w });
                }
                if est > pe && (w - pw).abs() > f64::EPSILON {
                    out.push(PrRecord { exercise_id: e.exercise_id.clone(), exercise_name: e.name.clone(), kind: "estimated_1rm".into(), previous: pe, best: est });
                }
                let ton = set.tonnage();
                if ton > pt && ton > 0.0 {
                    out.push(PrRecord { exercise_id: e.exercise_id.clone(), exercise_name: e.name.clone(), kind: "set_volume".into(), previous: pt, best: ton });
                }
            }
        }
    }
    out
}

/// Smallest sensible load jump for progression, by muscle group.
pub fn progression_jump(muscle: Muscle) -> f64 {
    if muscle.is_lower_body() {
        5.0
    } else {
        2.5
    }
}

/// Next load given a completed top set: add a jump when the top of the rep
/// range was reached, drop 5% when even the bottom was missed.
pub fn next_weight(current_kg: f64, reps_done: u32, rep_range: (u32, u32), muscle: Muscle) -> f64 {
    if reps_done >= rep_range.1 {
        current_kg + progression_jump(muscle)
    } else if reps_done < rep_range.0 {
        (current_kg * 0.95 * 2.0).round() / 2.0
    } else {
        current_kg
    }
}

/// Rest-timer state machine (per-exercise overrides live on the entry).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RestTimer {
    pub total_sec: u32,
    pub remaining_sec: u32,
    pub running: bool,
}

impl RestTimer {
    pub fn new(total_sec: u32) -> Self {
        RestTimer { total_sec, remaining_sec: total_sec, running: false }
    }
    pub fn start(&mut self) {
        self.running = true;
    }
    pub fn pause(&mut self) {
        self.running = false;
    }
    pub fn reset(&mut self) {
        self.remaining_sec = self.total_sec;
        self.running = false;
    }
    pub fn skip(&mut self) {
        self.remaining_sec = 0;
        self.running = false;
    }
    pub fn add(&mut self, sec: u32) {
        self.total_sec += sec;
        self.remaining_sec += sec;
    }
    /// Advance by elapsed seconds. Returns true when the timer finishes.
    pub fn tick(&mut self, elapsed_sec: u32) -> bool {
        if !self.running {
            return false;
        }
        self.remaining_sec = self.remaining_sec.saturating_sub(elapsed_sec);
        if self.remaining_sec == 0 {
            self.running = false;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ExecutionMode, Session, WorkoutSet};

    #[test]
    fn one_rm_formulas() {
        assert!((epley_1rm(100.0, 5) - 116.67).abs() < 0.1);
        assert!((epley_1rm(100.0, 1) - 100.0).abs() < f64::EPSILON);
        assert!(brzycki_1rm(100.0, 5) > 100.0);
    }

    #[test]
    fn plates_per_side() {
        let plates = plate_calculator(100.0, 20.0).expect("loadable");
        assert_eq!(plates, vec![(25.0, 1.0), (15.0, 1.0)]);
        assert!(plate_calculator(10.0, 20.0).is_err());
        assert_eq!(plate_calculator(61.0, 20.0).expect("loadable with 0.5 plates"), vec![(20.0, 1.0), (0.5, 1.0)]);
        assert!(plate_calculator(61.3, 20.0).is_err());
    }

    #[test]
    fn warmups_and_progression() {
        let w = warmup_sets(100.0);
        assert_eq!(w, vec![(40, 40.0), (60, 60.0), (75, 75.0), (90, 90.0)]);
        assert_eq!(next_weight(60.0, 12, (8, 12), Muscle::Chest), 62.5);
        assert_eq!(next_weight(60.0, 10, (8, 12), Muscle::Chest), 60.0);
        assert_eq!(next_weight(100.0, 4, (5, 8), Muscle::Quads), 95.0);
    }

    #[test]
    fn rest_timer_lifecycle() {
        let mut t = RestTimer::new(90);
        assert!(!t.tick(10));
        t.start();
        assert!(!t.tick(60));
        assert_eq!(t.remaining_sec, 30);
        t.add(30);
        assert_eq!(t.remaining_sec, 60);
        assert!(t.tick(60));
        assert_eq!(t.remaining_sec, 0);
    }

    fn session_with(id: &str, exercise: &str, weight: f64, reps: u32, date: &str) -> Session {
        let mut s = Session::new(id, "Test", date);
        let b = s.add_block("Main", ExecutionMode::Sequential);
        s.add_exercise(b, exercise, exercise, vec![WorkoutSet::working(weight, reps)]);
        s
    }

    #[test]
    fn pr_detection() {
        let prev = vec![session_with("s1", "bench-press", 80.0, 8, "2026-12-01")];
        let cand = session_with("s2", "bench-press", 85.0, 8, "2026-12-08");
        let prs = detect_prs(&prev, &cand);
        assert!(prs.iter().any(|p| p.kind == "weight" && p.best == 85.0));
        // First ever performance is not a PR.
        assert!(detect_prs(&[], &cand).is_empty());
        // Same load is not a PR.
        let same = session_with("s3", "bench-press", 80.0, 8, "2026-12-15");
        assert!(detect_prs(&prev, &same).iter().all(|p| p.kind != "weight"));
    }
}
