use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use xh_model::model::{
    Block, Equipment, ExecutionMode, Exercise, Muscle, Session, SetLocation, WorkoutSet,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Goal {
    Strength,
    Hypertrophy,
    FatLoss,
    General,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Experience {
    Beginner,
    Intermediate,
    Advanced,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VolumeLandmarks {
    pub muscle: Muscle,
    pub mev: u32,
    pub mav: u32,
    pub mrv: u32,
}

/// Weekly hard-set volume landmarks per muscle (common evidence-based ranges).
pub fn volume_landmarks(muscle: Muscle) -> VolumeLandmarks {
    let (mev, mav, mrv) = match muscle {
        Muscle::Chest | Muscle::Back => (10, 16, 22),
        Muscle::Quads | Muscle::Hamstrings | Muscle::Glutes | Muscle::Biceps | Muscle::Triceps => {
            (8, 14, 20)
        }
        Muscle::Shoulders => (8, 14, 22),
        Muscle::Calves | Muscle::Forearms | Muscle::Abs | Muscle::Obliques => (6, 12, 16),
        Muscle::Adductors | Muscle::Neck => (4, 8, 12),
        Muscle::FullBody | Muscle::Cardio | Muscle::Other => (0, 0, 0),
    };
    VolumeLandmarks {
        muscle,
        mev,
        mav,
        mrv,
    }
}

pub fn all_landmarks() -> Vec<VolumeLandmarks> {
    [
        Muscle::Chest,
        Muscle::Back,
        Muscle::Shoulders,
        Muscle::Biceps,
        Muscle::Triceps,
        Muscle::Forearms,
        Muscle::Abs,
        Muscle::Obliques,
        Muscle::Quads,
        Muscle::Hamstrings,
        Muscle::Glutes,
        Muscle::Calves,
        Muscle::Adductors,
        Muscle::Neck,
    ]
    .iter()
    .map(|&m| volume_landmarks(m))
    .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanRequest {
    pub goal: Goal,
    pub days_per_week: u8,
    pub session_minutes: u32,
    pub equipment: Vec<Equipment>,
    pub experience: Experience,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionTemplate {
    pub title: String,
    pub weekday: Option<u8>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GeneratedPlan {
    pub split_name: String,
    pub goal: Goal,
    pub days_per_week: u8,
    pub sessions: Vec<SessionTemplate>,
    pub weekly_sets_per_muscle: BTreeMap<Muscle, u32>,
    pub deload_every_weeks: u32,
    pub progression_rule: String,
}

fn rep_scheme(goal: Goal) -> (u32, u32, u32) {
    // (sets, low reps, high reps)
    match goal {
        Goal::Strength => (4, 3, 6),
        Goal::Hypertrophy => (3, 8, 12),
        Goal::FatLoss => (3, 10, 15),
        Goal::General => (3, 6, 10),
    }
}

#[allow(clippy::type_complexity)]
fn split_for_days(days: u8) -> (&'static str, Vec<(&'static str, Vec<Muscle>, Option<u8>)>) {
    use Muscle::{Back, Biceps, Calves, Chest, Glutes, Hamstrings, Quads, Shoulders, Triceps};
    match days.clamp(2, 6) {
        2 => (
            "Full Body (2-day rotation)",
            vec![
                ("Full Body A", vec![Quads, Chest, Back], Some(1)),
                ("Full Body B", vec![Hamstrings, Shoulders, Glutes], Some(4)),
            ],
        ),
        3 => (
            "Push / Pull / Legs (rotation)",
            vec![
                ("Push", vec![Chest, Shoulders, Triceps], Some(1)),
                ("Pull", vec![Back, Biceps], Some(3)),
                ("Legs", vec![Quads, Hamstrings, Glutes, Calves], Some(5)),
            ],
        ),
        4 => (
            "Upper / Lower",
            vec![
                ("Upper A", vec![Chest, Back, Shoulders, Triceps], Some(1)),
                ("Lower A", vec![Quads, Hamstrings, Glutes], Some(2)),
                ("Upper B", vec![Back, Chest, Biceps], Some(4)),
                ("Lower B", vec![Glutes, Quads, Calves], Some(5)),
            ],
        ),
        5 => (
            "Push / Pull / Legs + Upper / Lower",
            vec![
                ("Push", vec![Chest, Shoulders, Triceps], Some(1)),
                ("Pull", vec![Back, Biceps], Some(2)),
                ("Legs", vec![Quads, Hamstrings, Glutes], Some(3)),
                ("Upper", vec![Chest, Back, Shoulders], Some(4)),
                ("Lower", vec![Quads, Glutes, Calves], Some(5)),
            ],
        ),
        _ => (
            "Push / Pull / Legs x2",
            vec![
                ("Push A", vec![Chest, Shoulders, Triceps], Some(1)),
                ("Pull A", vec![Back, Biceps], Some(2)),
                ("Legs A", vec![Quads, Hamstrings, Glutes, Calves], Some(3)),
                ("Push B", vec![Chest, Triceps], Some(4)),
                ("Pull B", vec![Back, Biceps], Some(5)),
                ("Legs B", vec![Hamstrings, Glutes, Quads], Some(6)),
            ],
        ),
    }
}

fn pick_exercises<'a>(
    catalog: &'a [Exercise],
    muscle: Muscle,
    allowed: &[Equipment],
    count: usize,
    used: &mut Vec<String>,
) -> Vec<&'a Exercise> {
    let mut picked: Vec<&Exercise> = catalog
        .iter()
        .filter(|e| {
            e.primary == muscle
                && (allowed.contains(&e.equipment) || e.equipment == Equipment::BodyWeight)
                && !used.contains(&e.id)
        })
        .collect();
    // Prefer multi-joint-looking names first (compound lifts) for the lead lift.
    picked.sort_by_key(|e| std::cmp::Reverse(compound_score(&e.name)));
    picked.truncate(count);
    for e in &picked {
        used.push(e.id.clone());
    }
    picked
}

fn compound_score(name: &str) -> i32 {
    let n = name.to_lowercase();
    let mut s = 0;
    for kw in [
        "squat", "deadlift", "press", "row", "pull-up", "pullup", "thrust", "dip", "lunge",
    ] {
        if n.contains(kw) {
            s += 1;
        }
    }
    s
}

/// Generate a weekly split from the catalogue, honouring available equipment.
/// This is the plan-generator half that static starter routines (openGym)
/// do not have: the same request always yields the same plan, scaled by
/// goal, days, session length, equipment and experience.
pub fn generate_plan(catalog: &[Exercise], req: &PlanRequest) -> GeneratedPlan {
    let (sets_per_exercise, low, high) = rep_scheme(req.goal);
    let target_reps = u32::midpoint(low, high);
    let ex_per_muscle = if req.session_minutes > 0 && req.session_minutes <= 45 {
        1
    } else {
        2
    };
    let (split_name, days) = split_for_days(req.days_per_week);
    let mut allowed = req.equipment.clone();
    if !allowed.contains(&Equipment::BodyWeight) {
        allowed.push(Equipment::BodyWeight);
    }
    let mut used: Vec<String> = Vec::new();
    let mut sessions: Vec<SessionTemplate> = Vec::new();
    let mut weekly: BTreeMap<Muscle, u32> = BTreeMap::new();

    for (title, muscles, weekday) in &days {
        let mut block = Block {
            name: format!("{title} work"),
            mode: ExecutionMode::Sequential,
            exercises: Vec::new(),
        };
        for &muscle in muscles {
            let picks = pick_exercises(catalog, muscle, &allowed, ex_per_muscle, &mut used);
            for ex in picks {
                let sets: Vec<WorkoutSet> = (0..sets_per_exercise)
                    .map(|_| WorkoutSet {
                        weight_kg: if ex.equipment == Equipment::BodyWeight {
                            None
                        } else {
                            Some(0.0)
                        },
                        reps: Some(target_reps),
                        duration_sec: None,
                        distance_m: None,
                        rpe: None,
                        rir: None,
                        kind: xh_model::model::SetKind::Working,
                        done: false,
                        notes: String::new(),
                    })
                    .collect();
                *weekly.entry(ex.primary).or_insert(0) += sets_per_exercise;
                block.exercises.push(xh_model::model::ExerciseEntry {
                    exercise_id: ex.id.clone(),
                    name: ex.name.clone(),
                    sets,
                    rest_sec: Some(if req.goal == Goal::Strength { 180 } else { 90 }),
                });
            }
        }
        sessions.push(SessionTemplate {
            title: title.to_string(),
            weekday: *weekday,
            blocks: vec![block],
        });
    }

    let deload_every_weeks = match (req.goal, req.experience) {
        (Goal::Hypertrophy, Experience::Beginner) => 6,
        (Goal::Strength, _) => 4,
        _ => 5,
    };
    GeneratedPlan {
        split_name: split_name.to_string(),
        goal: req.goal,
        days_per_week: req.days_per_week.clamp(2, 6),
        sessions,
        weekly_sets_per_muscle: weekly,
        deload_every_weeks,
        progression_rule: format!(
            "Add the smallest jump ({}) when you hit the top of {}-{} reps; repeat the load inside the range; drop 5% below the bottom.",
            "2.5kg upper / 5kg lower", low, high
        ),
    }
}

/// Volume multiplier for a plan week (1-based): ramp inside a block, deload every Nth week.
pub fn volume_multiplier(week: u32, deload_every_weeks: u32) -> f64 {
    if deload_every_weeks > 0 && week.is_multiple_of(deload_every_weeks) {
        0.6
    } else {
        1.0 + 0.05 * (((week - 1) % deload_every_weeks.max(1)) as f64)
    }
}

/// Hard sets per primary muscle across the given sessions (catalogue lookup).
pub fn weekly_volume(sessions: &[Session], catalog: &[Exercise]) -> BTreeMap<Muscle, u32> {
    let mut map: BTreeMap<Muscle, u32> = BTreeMap::new();
    for s in sessions {
        for load in muscle_load(s, catalog) {
            *map.entry(load.0).or_insert(0) += load.1;
        }
    }
    map
}

/// (muscle, hard sets, share of session) for one session, busiest first.
/// This backs body-map browsing/summary views.
pub fn muscle_load(session: &Session, catalog: &[Exercise]) -> Vec<(Muscle, u32, f64)> {
    let mut counts: BTreeMap<Muscle, u32> = BTreeMap::new();
    for b in &session.blocks {
        for e in &b.exercises {
            let primary = catalog
                .iter()
                .find(|c| c.id == e.exercise_id)
                .map_or(Muscle::Other, |c| c.primary);
            let hard = e.sets.iter().filter(|s| s.kind.is_hard_set()).count() as u32;
            *counts.entry(primary).or_insert(0) += hard;
        }
    }
    let total: u32 = counts.values().sum();
    let mut out: Vec<(Muscle, u32, f64)> = counts
        .into_iter()
        .map(|(m, c)| {
            (
                m,
                c,
                if total > 0 {
                    c as f64 / total as f64
                } else {
                    0.0
                },
            )
        })
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.1));
    out
}

/// Most recent working performance (weight, reps) for an exercise in history.
pub fn last_performance(history: &[Session], exercise_id: &str) -> Option<(f64, u32)> {
    let mut sorted: Vec<&Session> = history.iter().collect();
    sorted.sort_by(|a, b| b.date.cmp(&a.date));
    for s in sorted {
        for b in &s.blocks {
            for e in &b.exercises {
                if e.exercise_id != exercise_id {
                    continue;
                }
                for set in e.sets.iter().rev() {
                    if set.kind.is_hard_set() {
                        return Some((set.weight_kg.unwrap_or(0.0), set.reps.unwrap_or(0)));
                    }
                }
            }
        }
    }
    None
}

/// A guided (trainer-style) run through a session: sets in execution order,
/// optional auto-fill from the last performance, like openGym's guided mode
/// and Apple Fitness+ trainer pacing.
pub struct GuidedSession {
    pub session: Session,
    pub order: Vec<SetLocation>,
    pub index: usize,
}

impl GuidedSession {
    pub fn new(session: Session) -> Self {
        let order = session.ordered_locations();
        GuidedSession {
            session,
            order,
            index: 0,
        }
    }

    pub fn autofill_from_history(&mut self, history: &[Session]) {
        let mut ids: Vec<String> = Vec::new();
        for b in &self.session.blocks {
            for e in &b.exercises {
                if !ids.contains(&e.exercise_id) {
                    ids.push(e.exercise_id.clone());
                }
            }
        }
        let fills: Vec<(String, Option<(f64, u32)>)> = ids
            .iter()
            .map(|id| (id.clone(), last_performance(history, id)))
            .collect();
        for b in &mut self.session.blocks {
            for e in &mut b.exercises {
                let Some((_, Some((w, r)))) = fills.iter().find(|(id, _)| id == &e.exercise_id)
                else {
                    continue;
                };
                for set in &mut e.sets {
                    if set.kind.is_hard_set() && set.weight_kg.is_none() {
                        if *w > 0.0 {
                            set.weight_kg = Some(*w);
                        }
                        if set.reps.is_none() {
                            set.reps = Some(*r);
                        }
                    }
                }
            }
        }
    }

    pub fn current(&self) -> Option<SetLocation> {
        self.order.get(self.index).copied()
    }

    pub fn is_finished(&self) -> bool {
        self.index >= self.order.len()
    }

    pub fn progress(&self) -> (usize, usize) {
        (self.index.min(self.order.len()), self.order.len())
    }

    /// Mark the current set done (optionally recording its weight/reps) and advance.
    pub fn complete_current(
        &mut self,
        weight_kg: Option<f64>,
        reps: Option<u32>,
    ) -> Option<SetLocation> {
        self.complete_current_full(weight_kg, reps, None)
    }

    /// Mark the current set done, recording weight/reps/RIR, and advance.
    pub fn complete_current_full(
        &mut self,
        weight_kg: Option<f64>,
        reps: Option<u32>,
        rir: Option<f64>,
    ) -> Option<SetLocation> {
        let loc = self.current()?;
        if let Some(set) = self.session.get_set_mut(loc) {
            set.done = true;
            if let Some(w) = weight_kg {
                set.weight_kg = Some(w);
            }
            if let Some(r) = reps {
                set.reps = Some(r);
            }
            if let Some(v) = rir {
                set.rir = Some(v);
            }
        }
        self.index += 1;
        Some(loc)
    }

    /// Skip the current set without marking it done, and advance.
    pub fn skip_current(&mut self) -> Option<SetLocation> {
        let loc = self.current()?;
        self.index += 1;
        Some(loc)
    }

    /// JSON snapshot for clients (server/PWA/native shells): the session,
    /// the execution order, where we are, and the current set with its
    /// per-exercise rest time.
    pub fn snapshot(&self) -> Value {
        let current = self.current().map(|loc| {
            let entry = &self.session.blocks[loc.block].exercises[loc.exercise];
            let set = &entry.sets[loc.set];
            json!({
                "block": loc.block,
                "exercise": loc.exercise,
                "set": loc.set,
                "set_number": loc.set + 1,
                "exercise_id": entry.exercise_id,
                "name": entry.name,
                "weight_kg": set.weight_kg,
                "reps": set.reps,
                "duration_sec": set.duration_sec,
                "rir": set.rir,
                "rpe": set.rpe,
                "rest_sec": entry.rest_sec,
                "kind": set.kind,
            })
        });
        json!({
            "session": self.session,
            "order": self.order,
            "index": self.index,
            "current": current,
            "progress": { "done": self.index.min(self.order.len()), "total": self.order.len() },
            "finished": self.is_finished(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::seed_catalog;
    use xh_model::model::{ExecutionMode, Session, WorkoutSet};

    #[test]
    fn plan_respects_equipment() {
        let cat = seed_catalog();
        let req = PlanRequest {
            goal: Goal::Hypertrophy,
            days_per_week: 3,
            session_minutes: 60,
            equipment: vec![Equipment::BodyWeight],
            experience: Experience::Beginner,
        };
        let plan = generate_plan(&cat, &req);
        assert_eq!(plan.sessions.len(), 3);
        for s in &plan.sessions {
            for b in &s.blocks {
                for e in &b.exercises {
                    let ex = cat
                        .iter()
                        .find(|c| c.id == e.exercise_id)
                        .expect("in catalog");
                    assert_eq!(
                        ex.equipment,
                        Equipment::BodyWeight,
                        "{} is not bodyweight",
                        ex.name
                    );
                }
            }
        }
        assert!(plan.weekly_sets_per_muscle.values().sum::<u32>() > 0);
    }

    #[test]
    fn plan_uses_available_barbell_and_deload() {
        let cat = seed_catalog();
        let req = PlanRequest {
            goal: Goal::Strength,
            days_per_week: 4,
            session_minutes: 75,
            equipment: vec![Equipment::Barbell, Equipment::Dumbbell],
            experience: Experience::Intermediate,
        };
        let plan = generate_plan(&cat, &req);
        assert_eq!(plan.split_name, "Upper / Lower");
        assert_eq!(plan.deload_every_weeks, 4);
        assert!((volume_multiplier(4, 4) - 0.6).abs() < f64::EPSILON);
        assert!((volume_multiplier(2, 4) - 1.05).abs() < f64::EPSILON);
    }

    #[test]
    fn guided_order_autofill_and_volume() {
        let cat = seed_catalog();
        let mut prev = Session::new("p", "Prev", "2026-12-23");
        let b = prev.add_block("Main", ExecutionMode::Sequential);
        prev.add_exercise(
            b,
            "bench-press",
            "Bench Press",
            vec![WorkoutSet::working(80.0, 8)],
        );
        let mut cur = Session::new("c", "Today", "2026-12-30");
        let b = cur.add_block("Main", ExecutionMode::Sequential);
        cur.add_exercise(
            b,
            "bench-press",
            "Bench Press",
            vec![
                WorkoutSet {
                    weight_kg: None,
                    reps: Some(8),
                    duration_sec: None,
                    distance_m: None,
                    rpe: None,
                    rir: None,
                    kind: xh_model::model::SetKind::Working,
                    done: false,
                    notes: String::new(),
                },
                WorkoutSet::working(0.0, 8),
            ],
        );
        let mut guided = GuidedSession::new(cur);
        guided.autofill_from_history(&[prev.clone()]);
        let first = guided.current().expect("first set");
        assert_eq!(
            guided.session.get_set(first).expect("set").weight_kg,
            Some(80.0)
        );
        guided.complete_current(Some(82.5), Some(8));
        guided.complete_current(None, None);
        assert!(guided.is_finished());

        let vol = weekly_volume(&[prev], &cat);
        assert_eq!(vol[&Muscle::Chest], 1);
        let lm = volume_landmarks(Muscle::Chest);
        assert!(lm.mev <= lm.mav && lm.mav <= lm.mrv);
    }

    #[test]
    fn guided_skip_rir_and_snapshot() {
        let mut cur = Session::new("c", "Today", "2026-12-30");
        let b = cur.add_block("Main", ExecutionMode::Sequential);
        cur.add_exercise(
            b,
            "bench-press",
            "Bench Press",
            vec![WorkoutSet::working(80.0, 8), WorkoutSet::working(80.0, 8)],
        );
        cur.blocks[b].exercises[0].rest_sec = Some(120);
        let mut guided = GuidedSession::new(cur);
        let snap = guided.snapshot();
        assert_eq!(snap["progress"]["total"], 2);
        assert_eq!(snap["current"]["name"], "Bench Press");
        assert_eq!(snap["current"]["rest_sec"], 120);
        assert_eq!(snap["current"]["set_number"], 1);
        guided.skip_current();
        assert!(
            !guided
                .session
                .get_set(SetLocation {
                    block: 0,
                    exercise: 0,
                    set: 0
                })
                .expect("set")
                .done
        );
        guided.complete_current_full(Some(82.5), Some(7), Some(1.0));
        let set = guided
            .session
            .get_set(SetLocation {
                block: 0,
                exercise: 0,
                set: 1,
            })
            .expect("set");
        assert!(set.done);
        assert_eq!(set.rir, Some(1.0));
        assert!(guided.is_finished());
        assert!(guided.snapshot()["finished"].as_bool().unwrap());
    }
}
