use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use xh_model::model::{Muscle, Session};

/// Why an estimated 1RM can be missing: outside a formula's valid rep range
/// the estimate is not meaningful, so callers show this instead of a number.
pub const ONE_RM_TOO_MANY_REPS_NOTE: &str = "too many reps to estimate";

/// Epley estimated one-rep max: w * (1 + r/30), valid for 2..=12 reps.
/// A single rep is the weight itself; anything else returns None.
pub fn epley_1rm(weight_kg: f64, reps: u32) -> Option<f64> {
    match reps {
        1 => Some(weight_kg),
        2..=12 => Some(weight_kg * (1.0 + reps as f64 / 30.0)),
        _ => None,
    }
}

/// Brzycki estimated one-rep max: w * 36 / (37 - r), valid for 2..=10 reps.
/// A single rep is the weight itself; anything else returns None.
pub fn brzycki_1rm(weight_kg: f64, reps: u32) -> Option<f64> {
    match reps {
        1 => Some(weight_kg),
        2..=10 => Some(weight_kg * 36.0 / (37.0 - reps as f64)),
        _ => None,
    }
}

pub fn plate_calculator(target_kg: f64, bar_kg: f64) -> Result<Vec<(f64, f64)>, String> {
    plate_calculator_unit(
        target_kg,
        bar_kg,
        &[25.0, 20.0, 15.0, 10.0, 5.0, 2.5, 1.25, 0.5],
    )
}

/// Plates per side for a target load. Returns (`plate_kg`, `count_per_side`)
/// pairs, largest first. Errors when the load is below the bar or cannot
/// be made exactly with the given plates.
///
/// The exact load is found by a small bounded DP in centi-kg units
/// (fewest plates; ties keep the largest plate first). Plain greedy
/// largest-first is *not* exact for the standard set — e.g. 156.5 kg
/// per side greedily takes 6×25 + 5 + 1.25 and strands 0.25 kg, while
/// an exact loading exists. Loads too large for the DP table fall back
/// to the greedy pass.
pub fn plate_calculator_unit(
    target_kg: f64,
    bar_kg: f64,
    plates: &[f64],
) -> Result<Vec<(f64, f64)>, String> {
    if target_kg < bar_kg {
        return Err(format!(
            "target {target_kg:.2}kg is below the {bar_kg:.2}kg bar"
        ));
    }
    let desired = (target_kg - bar_kg) / 2.0;
    let usable: Vec<f64> = plates.iter().copied().filter(|p| *p > 0.0).collect();
    if usable.is_empty() {
        return if desired.abs() <= 0.005 {
            Ok(Vec::new())
        } else {
            Err(format!(
                "cannot load {target_kg:.2}kg exactly; {desired:.2}kg per side left over"
            ))
        };
    }
    // DP in centi-kg when the load is centi-exact and bounded.
    let amount_f = desired * 100.0;
    let amount = amount_f.round();
    if amount_f >= 0.0 && (amount_f - amount).abs() < 1e-6 && amount <= 2_000_000.0 {
        let amount = amount as i64;
        let mut coins: Vec<(i64, f64)> = Vec::new();
        for &p in &usable {
            let c = (p * 100.0).round() as i64;
            if c > 0 && (p * 100.0 - c as f64).abs() < 1e-6 && !coins.iter().any(|(v, _)| *v == c) {
                coins.push((c, p));
            }
        }
        coins.sort_by_key(|a| std::cmp::Reverse(a.0));
        if !coins.is_empty() && coins.iter().all(|(c, _)| *c > 0) {
            let n = amount as usize;
            let mut best: Vec<Option<u32>> = vec![None; n + 1];
            let mut choice: Vec<i64> = vec![-1; n + 1];
            best[0] = Some(0);
            for a in 1..=n {
                let a_i = a as i64;
                for &(c, _p) in &coins {
                    if c <= a_i {
                        if let Some(prev) = best[(a_i - c) as usize] {
                            let cand = prev + 1;
                            let better = match best[a] {
                                None => true,
                                Some(cur) => cand < cur,
                            };
                            if better {
                                best[a] = Some(cand);
                                choice[a] = c;
                            }
                        }
                    }
                }
            }
            if best[n].is_some() {
                let mut counts: Vec<(f64, f64)> = Vec::new();
                let mut rem = amount;
                while rem > 0 {
                    let c = choice[rem as usize];
                    if c <= 0 {
                        break;
                    }
                    let plate = coins.iter().find(|(v, _)| *v == c).map_or(0.0, |(_, p)| *p);
                    if let Some(last) = counts
                        .iter_mut()
                        .find(|(p, _)| p.to_bits() == plate.to_bits())
                    {
                        last.1 += 1.0;
                    } else {
                        counts.push((plate, 1.0));
                    }
                    rem -= c;
                }
                counts.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
                return Ok(counts);
            }
            return Err(format!(
                "cannot load {target_kg:.2}kg exactly; {desired:.2}kg per side left over"
            ));
        }
    }
    // Greedy fallback for very large or non-centi-exact loads.
    let mut remaining = desired;
    let mut out: Vec<(f64, f64)> = Vec::new();
    for &p in &usable {
        let count = (remaining / p).floor();
        if count >= 1.0 {
            out.push((p, count));
            remaining -= count * p;
        }
    }
    if remaining.abs() > 0.005 {
        return Err(format!(
            "cannot load {target_kg:.2}kg exactly; {remaining:.2}kg per side left over"
        ));
    }
    Ok(out)
}

/// Warm-up percentages of a working weight (Treening-style generator).
pub fn warmup_sets(working_weight_kg: f64) -> Vec<(u32, f64)> {
    [40u32, 60, 75, 90]
        .iter()
        .map(|&pct| {
            (
                pct,
                (working_weight_kg * pct as f64 / 100.0 * 2.0).round() / 2.0,
            )
        })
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
                    let est = epley_1rm(w, reps).unwrap_or(w);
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
                let est = epley_1rm(w, reps).unwrap_or(w);
                if w > pw {
                    out.push(PrRecord {
                        exercise_id: e.exercise_id.clone(),
                        exercise_name: e.name.clone(),
                        kind: "weight".into(),
                        previous: pw,
                        best: w,
                    });
                }
                if est > pe && (w - pw).abs() > f64::EPSILON {
                    out.push(PrRecord {
                        exercise_id: e.exercise_id.clone(),
                        exercise_name: e.name.clone(),
                        kind: "estimated_1rm".into(),
                        previous: pe,
                        best: est,
                    });
                }
                let ton = set.tonnage();
                if ton > pt && ton > 0.0 {
                    out.push(PrRecord {
                        exercise_id: e.exercise_id.clone(),
                        exercise_name: e.name.clone(),
                        kind: "set_volume".into(),
                        previous: pt,
                        best: ton,
                    });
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

/// Named progression systems (openGym-style), each explaining itself.
/// `performed` is reps per set (or seconds per set for `Time`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressionSystem {
    Linear,
    Greyskull,
    Double,
    Triple,
    Time,
}

impl ProgressionSystem {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProgressionSystem::Linear => "linear",
            ProgressionSystem::Greyskull => "greyskull",
            ProgressionSystem::Double => "double",
            ProgressionSystem::Triple => "triple",
            ProgressionSystem::Time => "time",
        }
    }
    pub fn explain(&self) -> &'static str {
        match self {
            ProgressionSystem::Linear => "Add the smallest jump when every set hits the top of the range; missed reps never add load.",
            ProgressionSystem::Greyskull => "Greyskull LP: three sets, last set AMRAP; add a jump when the AMRAP set clears the top, reset 10% when it falls below the bottom.",
            ProgressionSystem::Double => "Double progression: build reps inside the range at one load, add load only when every set reaches the top.",
            ProgressionSystem::Triple => "Triple progression: build reps to the top, then add a set, then add load once sets are built.",
            ProgressionSystem::Time => "Time progression: extend the hold/work interval by 5 seconds when every set reaches the top duration.",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProgressionAdvice {
    pub system: ProgressionSystem,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_weight_kg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_reps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_sets: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_sec: Option<u32>,
    pub deload: bool,
    pub explanation: String,
}

fn round_half(v: f64) -> f64 {
    (v * 2.0).round() / 2.0
}

/// Next step under a named progression system. Missed reps never add load;
/// stalls below the bottom of the range trigger a deload.
pub fn progression_advice(
    system: ProgressionSystem,
    muscle: Muscle,
    weight_kg: f64,
    performed: &[u32],
    range: (u32, u32),
    current_sets: u32,
) -> ProgressionAdvice {
    let (bottom, top) = range;
    let jump = progression_jump(muscle);
    let base = |next_weight_kg, next_reps, next_sets, add_sec, deload, explanation: String| {
        ProgressionAdvice {
            system,
            next_weight_kg,
            next_reps,
            next_sets,
            add_sec,
            deload,
            explanation,
        }
    };
    if performed.is_empty() {
        return base(
            Some(weight_kg),
            None,
            None,
            None,
            false,
            "No sets logged yet - perform the lift inside the range, then progress. ".to_string()
                + system.explain(),
        );
    }
    let all_top = performed.iter().all(|&r| r >= top);
    let all_below = performed.iter().all(|&r| r < bottom);
    let max_done = *performed.iter().max().unwrap_or(&0);
    match system {
        ProgressionSystem::Linear => {
            if all_top {
                base(
                    Some(weight_kg + jump),
                    None,
                    None,
                    None,
                    false,
                    format!("Every set hit the top ({top} reps): add {jump:.1}kg."),
                )
            } else if all_below {
                base(
                    Some(round_half(weight_kg * 0.95)),
                    None,
                    None,
                    None,
                    true,
                    "Every set missed the bottom of the range: deload 5% and rebuild.".to_string(),
                )
            } else {
                base(Some(weight_kg), Some(bottom), None, None, false,
                    "Repeat the load and reach the bottom of the range on every set before adding weight.".to_string())
            }
        }
        ProgressionSystem::Greyskull => {
            let amrap = *performed.last().unwrap_or(&0);
            if amrap >= top {
                base(
                    Some(weight_kg + jump),
                    None,
                    None,
                    None,
                    false,
                    format!("AMRAP set reached {amrap} reps: add {jump:.1}kg (Greyskull LP)."),
                )
            } else if amrap < bottom {
                base(
                    Some(round_half(weight_kg * 0.90)),
                    None,
                    None,
                    None,
                    true,
                    "AMRAP set fell below the bottom: reset 10% and build back up (Greyskull LP)."
                        .to_string(),
                )
            } else {
                base(
                    Some(weight_kg),
                    None,
                    None,
                    None,
                    false,
                    "AMRAP set inside the range: keep the load and beat the last AMRAP."
                        .to_string(),
                )
            }
        }
        ProgressionSystem::Double => {
            if all_top {
                base(
                    Some(weight_kg + jump),
                    None,
                    None,
                    None,
                    false,
                    format!("Every set reached the top ({top} reps): add {jump:.1}kg."),
                )
            } else {
                base(
                    Some(weight_kg),
                    Some((max_done + 1).min(top)),
                    None,
                    None,
                    false,
                    format!("Stay at {weight_kg:.1}kg and build toward {top} reps on every set."),
                )
            }
        }
        ProgressionSystem::Triple => {
            if !all_top {
                base(
                    Some(weight_kg),
                    Some((max_done + 1).min(top)),
                    Some(current_sets.max(1)),
                    None,
                    false,
                    format!(
                        "Build reps toward {top} at {weight_kg:.1}kg before adding sets or load."
                    ),
                )
            } else if current_sets < 5 {
                base(Some(weight_kg), Some(bottom), Some(current_sets + 1), None, false,
                    "Reps are built: add one set at the same load, back at the bottom of the range.".to_string())
            } else {
                base(
                    Some(weight_kg + jump),
                    Some(bottom),
                    Some(3),
                    None,
                    false,
                    format!("Reps and sets are built: add {jump:.1}kg and restart the ladder."),
                )
            }
        }
        ProgressionSystem::Time => {
            if all_top {
                base(
                    None,
                    None,
                    None,
                    Some(5),
                    false,
                    format!("Every interval reached {top}s: add 5 seconds next time."),
                )
            } else if all_below {
                base(
                    None,
                    None,
                    None,
                    Some(0),
                    false,
                    "Intervals are below the bottom of the range: hold the duration and build up."
                        .to_string(),
                )
            } else {
                base(
                    None,
                    None,
                    None,
                    Some(0),
                    false,
                    format!("Stay at this duration until every interval reaches {top}s."),
                )
            }
        }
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
        RestTimer {
            total_sec,
            remaining_sec: total_sec,
            running: false,
        }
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
    use xh_model::model::{ExecutionMode, Session, WorkoutSet};

    #[test]
    fn one_rm_formulas() {
        assert!((epley_1rm(100.0, 5).unwrap() - 116.67).abs() < 0.1);
        assert!((epley_1rm(100.0, 1).unwrap() - 100.0).abs() < f64::EPSILON);
        assert!((brzycki_1rm(100.0, 5).unwrap() - 112.5).abs() < f64::EPSILON);
        // valid-range edges (v0.10): above the range there is no estimate,
        // never an inflated number (100kg x 40 must not become 2000kg).
        assert!(epley_1rm(100.0, 12).is_some());
        assert!(epley_1rm(100.0, 13).is_none());
        assert!(brzycki_1rm(100.0, 10).is_some());
        assert!(brzycki_1rm(100.0, 11).is_none());
        assert!(epley_1rm(100.0, 40).is_none());
        assert!(brzycki_1rm(100.0, 40).is_none());
        assert!(epley_1rm(100.0, 0).is_none());
    }

    #[test]
    fn plates_per_side() {
        let plates = plate_calculator(100.0, 20.0).expect("loadable");
        assert_eq!(plates, vec![(25.0, 1.0), (15.0, 1.0)]);
        assert!(plate_calculator(10.0, 20.0).is_err());
        assert_eq!(
            plate_calculator(61.0, 20.0).expect("loadable with 0.5 plates"),
            vec![(20.0, 1.0), (0.5, 1.0)]
        );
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
    fn named_progressions_cover_systems() {
        use ProgressionSystem::*;
        // Linear: top of range adds, missed reps never add.
        let a = progression_advice(Linear, Muscle::Chest, 60.0, &[12, 12, 12], (8, 12), 3);
        assert_eq!(a.next_weight_kg, Some(62.5));
        let a = progression_advice(Linear, Muscle::Chest, 60.0, &[8, 7, 8], (8, 12), 3);
        assert_eq!(a.next_weight_kg, Some(60.0));
        assert!(!a.deload);
        // Linear stall below bottom deloads 5%.
        let a = progression_advice(Linear, Muscle::Chest, 60.0, &[5, 4], (8, 12), 2);
        assert_eq!(a.next_weight_kg, Some(57.0));
        assert!(a.deload);
        // Greyskull: AMRAP clears top adds; below bottom resets 10%.
        let a = progression_advice(Greyskull, Muscle::Quads, 100.0, &[5, 5, 9], (5, 8), 3);
        assert_eq!(a.next_weight_kg, Some(105.0));
        let a = progression_advice(Greyskull, Muscle::Quads, 100.0, &[5, 5, 3], (5, 8), 3);
        assert_eq!(a.next_weight_kg, Some(90.0));
        assert!(a.deload);
        // Double: build reps, then load.
        let a = progression_advice(Double, Muscle::Chest, 60.0, &[10, 10, 10], (8, 12), 3);
        assert_eq!(a.next_weight_kg, Some(60.0));
        assert_eq!(a.next_reps, Some(11));
        let a = progression_advice(Double, Muscle::Chest, 60.0, &[12, 12], (8, 12), 2);
        assert_eq!(a.next_weight_kg, Some(62.5));
        // Triple: reps -> sets -> load.
        let a = progression_advice(Triple, Muscle::Back, 60.0, &[12, 12, 12], (8, 12), 3);
        assert_eq!(a.next_sets, Some(4));
        assert_eq!(a.next_weight_kg, Some(60.0));
        let a = progression_advice(
            Triple,
            Muscle::Back,
            60.0,
            &[12, 12, 12, 12, 12],
            (8, 12),
            5,
        );
        assert_eq!(a.next_weight_kg, Some(62.5));
        assert_eq!(a.next_sets, Some(3));
        // Time: add seconds.
        let a = progression_advice(Time, Muscle::Abs, 0.0, &[60, 60], (45, 60), 2);
        assert_eq!(a.add_sec, Some(5));
        let a = progression_advice(Time, Muscle::Abs, 0.0, &[30], (45, 60), 1);
        assert_eq!(a.add_sec, Some(0));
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
        s.add_exercise(
            b,
            exercise,
            exercise,
            vec![WorkoutSet::working(weight, reps)],
        );
        s
    }

    #[test]
    fn pr_detection() {
        let prev = vec![session_with("s1", "bench-press", 80.0, 8, "2026-12-01")];
        let cand = session_with("s2", "bench-press", 85.0, 8, "2026-12-08");
        let prs = detect_prs(&prev, &cand);
        assert!(prs
            .iter()
            .any(|p| p.kind == "weight" && (p.best - 85.0).abs() < 1e-9));
        // First ever performance is not a PR.
        assert_eq!(
            detect_prs(&[], &cand),
            [] as [crate::performance::PrRecord; 0]
        );
        // Same load is not a PR.
        let same = session_with("s3", "bench-press", 80.0, 8, "2026-12-15");
        assert!(detect_prs(&prev, &same).iter().all(|p| p.kind != "weight"));
    }
}

#[cfg(test)]
mod prop_tests {
    //! FND-05 property tests: 1RM monotonicity and the plate
    //! calculator's exactness (1,000 cases each).
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1_000))]

        #[test]
        fn epley_monotonic_in_weight_and_reps(
            w1 in 0.0f64..500.0,
            dw in 0.0f64..500.0,
            reps in 1u32..=12,
        ) {
            let lo = epley_1rm(w1, reps).expect("in range");
            let hi = epley_1rm(w1 + dw, reps).expect("in range");
            prop_assert!(hi >= lo);
            if reps > 1 {
                let prev = epley_1rm(w1, reps - 1).expect("in range");
                prop_assert!(lo >= prev);
            }
        }

        #[test]
        fn brzycki_monotonic_in_weight_and_reps(
            w1 in 0.0f64..500.0,
            dw in 0.0f64..500.0,
            reps in 2u32..=10,
        ) {
            let lo = brzycki_1rm(w1, reps).expect("in range");
            let hi = brzycki_1rm(w1 + dw, reps).expect("in range");
            prop_assert!(hi >= lo);
            let prev = brzycki_1rm(w1, reps - 1).expect("in range");
            prop_assert!(lo >= prev);
        }

        #[test]
        fn plate_calculator_any_target_within_half_kilo_per_side(
            // ANY target in [bar, bar+400] in 0.25 kg steps.
            steps in 0u32..=1600,
        ) {
            let bar = 20.0;
            let target = bar + steps as f64 * 0.25;
            let desired_per_side = (target - bar) / 2.0;
            if let Ok(plates) = plate_calculator(target, bar) {
                let loaded: f64 = plates.iter().map(|(p, n)| p * *n).sum();
                // Loaded within the smallest plate (0.5 kg) per side.
                prop_assert!((loaded - desired_per_side).abs() <= 0.5 + 1e-9);
            } else {
                // Exact loading is impossible only when the desired
                // per-side load sits between 0.5 kg plate steps;
                // the nearest achievable load is still within 0.5.
                let nearest = (desired_per_side / 0.5).round() * 0.5;
                prop_assert!((nearest - desired_per_side).abs() > 0.005);
                prop_assert!((nearest - desired_per_side).abs() <= 0.5 + 1e-9);
            }
        }
    }
}
