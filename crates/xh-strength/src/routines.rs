//! Starter routines (openGym-style named routines that load as sessions):
//! Push/Pull/Legs, Upper/Lower, Full Body and 5x5, built over the seed
//! catalogue ids so they are loadable and guided-startable immediately.

use crate::performance::ProgressionSystem;
use serde::Serialize;
use xh_model::model::{ExecutionMode, ExerciseEntry, Session, SetKind, WorkoutSet};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RoutineDay {
    pub title: String,
    /// Monday = 1 .. Sunday = 7, when the routine suggests a weekday.
    pub weekday: Option<u8>,
    pub exercises: Vec<ExerciseEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StarterRoutine {
    pub id: String,
    pub name: String,
    pub description: String,
    pub progression: ProgressionSystem,
    pub days: Vec<RoutineDay>,
}

fn ex(id: &str, name: &str, reps: u32, sets: u32, rest_sec: u32) -> ExerciseEntry {
    ExerciseEntry {
        exercise_id: id.to_string(),
        name: name.to_string(),
        sets: (0..sets)
            .map(|_| WorkoutSet::working(0.0, reps))
            .map(|mut s| {
                s.weight_kg = None;
                s
            })
            .collect(),
        rest_sec: Some(rest_sec),
    }
}

fn timed(id: &str, name: &str, duration_sec: u32, sets: u32) -> ExerciseEntry {
    ExerciseEntry {
        exercise_id: id.to_string(),
        name: name.to_string(),
        sets: (0..sets)
            .map(|_| WorkoutSet {
                weight_kg: None,
                reps: None,
                duration_sec: Some(duration_sec),
                distance_m: None,
                rpe: None,
                rir: None,
                kind: SetKind::Timed,
                done: false,
                notes: String::new(),
            })
            .collect(),
        rest_sec: Some(60),
    }
}

fn day(title: &str, weekday: u8, exercises: Vec<ExerciseEntry>) -> RoutineDay {
    RoutineDay {
        title: title.to_string(),
        weekday: Some(weekday),
        exercises,
    }
}

/// The starter routine library. Weights are left blank for guided
/// auto-fill from history; reps/sets/rest are preset.
pub fn starter_routines() -> Vec<StarterRoutine> {
    vec![
        StarterRoutine {
            id: "push-pull-legs".to_string(),
            name: "Push / Pull / Legs".to_string(),
            description: "Classic three-way split: pressing, pulling, then legs.".to_string(),
            progression: ProgressionSystem::Double,
            days: vec![
                day("Push", 1, vec![
                    ex("bench-press", "Bench Press", 8, 4, 180),
                    ex("overhead-press", "Overhead Press", 10, 3, 120),
                    ex("incline-db-press", "Incline Dumbbell Press", 10, 3, 90),
                    ex("lateral-raise", "Lateral Raise", 15, 3, 60),
                    ex("triceps-pushdown", "Triceps Pushdown", 12, 3, 60),
                ]),
                day("Pull", 3, vec![
                    ex("pull-up", "Pull-Up", 8, 4, 120),
                    ex("barbell-row", "Barbell Row", 10, 4, 120),
                    ex("lat-pulldown", "Lat Pulldown", 12, 3, 90),
                    ex("dumbbell-curl", "Dumbbell Curl", 12, 3, 60),
                    ex("hammer-curl", "Hammer Curl", 12, 2, 60),
                ]),
                day("Legs", 5, vec![
                    ex("squat", "Barbell Squat", 6, 4, 180),
                    ex("romanian-deadlift", "Romanian Deadlift", 10, 3, 120),
                    ex("leg-press", "Leg Press", 12, 3, 90),
                    ex("calf-raise", "Calf Raise", 15, 4, 60),
                    timed("plank", "Plank", 60, 3),
                ]),
            ],
        },
        StarterRoutine {
            id: "upper-lower".to_string(),
            name: "Upper / Lower".to_string(),
            description: "Four-day upper/lower split hitting everything twice a week.".to_string(),
            progression: ProgressionSystem::Linear,
            days: vec![
                day("Upper A", 1, vec![
                    ex("bench-press", "Bench Press", 8, 4, 180),
                    ex("barbell-row", "Barbell Row", 10, 4, 120),
                    ex("overhead-press", "Overhead Press", 10, 3, 120),
                    ex("triceps-pushdown", "Triceps Pushdown", 12, 3, 60),
                    ex("dumbbell-curl", "Dumbbell Curl", 12, 3, 60),
                ]),
                day("Lower A", 2, vec![
                    ex("squat", "Barbell Squat", 6, 4, 180),
                    ex("romanian-deadlift", "Romanian Deadlift", 10, 3, 120),
                    ex("leg-press", "Leg Press", 12, 3, 90),
                    ex("calf-raise", "Calf Raise", 15, 4, 60),
                ]),
                day("Upper B", 4, vec![
                    ex("incline-db-press", "Incline Dumbbell Press", 10, 4, 120),
                    ex("lat-pulldown", "Lat Pulldown", 12, 3, 90),
                    ex("lateral-raise", "Lateral Raise", 15, 3, 60),
                    ex("hammer-curl", "Hammer Curl", 12, 3, 60),
                    ex("bench-dip", "Bench Dip", 12, 3, 60),
                ]),
                day("Lower B", 5, vec![
                    ex("deadlift", "Deadlift", 5, 4, 240),
                    ex("goblet-squat", "Goblet Squat", 12, 3, 90),
                    ex("hip-thrust", "Hip Thrust", 12, 3, 90),
                    timed("plank", "Plank", 60, 3),
                ]),
            ],
        },
        StarterRoutine {
            id: "full-body".to_string(),
            name: "Full Body".to_string(),
            description: "Three full-body sessions a week - the simplest complete routine.".to_string(),
            progression: ProgressionSystem::Linear,
            days: vec![
                day("Full Body A", 1, vec![
                    ex("squat", "Barbell Squat", 8, 3, 180),
                    ex("bench-press", "Bench Press", 8, 3, 120),
                    ex("barbell-row", "Barbell Row", 10, 3, 120),
                    ex("plank", "Plank", 12, 3, 60),
                ]),
                day("Full Body B", 3, vec![
                    ex("deadlift", "Deadlift", 6, 3, 240),
                    ex("overhead-press", "Overhead Press", 10, 3, 120),
                    ex("lat-pulldown", "Lat Pulldown", 12, 3, 90),
                    ex("goblet-squat", "Goblet Squat", 12, 2, 60),
                ]),
                day("Full Body C", 5, vec![
                    ex("squat", "Barbell Squat", 8, 3, 180),
                    ex("incline-db-press", "Incline Dumbbell Press", 10, 3, 120),
                    ex("pull-up", "Pull-Up", 8, 3, 120),
                    ex("dumbbell-curl", "Dumbbell Curl", 12, 2, 60),
                ]),
            ],
        },
        StarterRoutine {
            id: "five-by-five".to_string(),
            name: "5x5".to_string(),
            description: "Five sets of five on squat, bench press and barbell row - add weight every session you complete it.".to_string(),
            progression: ProgressionSystem::Linear,
            days: vec![
                day("5x5 A", 1, vec![
                    ex("squat", "Barbell Squat", 5, 5, 240),
                    ex("bench-press", "Bench Press", 5, 5, 240),
                    ex("barbell-row", "Barbell Row", 5, 5, 180),
                ]),
                day("5x5 B", 3, vec![
                    ex("squat", "Barbell Squat", 5, 5, 240),
                    ex("overhead-press", "Overhead Press", 5, 5, 240),
                    ex("deadlift", "Deadlift", 5, 3, 300),
                ]),
            ],
        },
    ]
}

pub fn starter_routine(id: &str) -> Option<StarterRoutine> {
    starter_routines().into_iter().find(|r| r.id == id)
}

impl StarterRoutine {
    /// Build a concrete session from one day of this routine.
    pub fn session(&self, day_index: usize, date: &str, id: impl Into<String>) -> Option<Session> {
        let day = self.days.get(day_index)?;
        let mut session = Session::new(id, format!("{} ({})", self.name, day.title), date);
        let b = session.add_block("Main", ExecutionMode::Sequential);
        for entry in &day.exercises {
            session.blocks[b].exercises.push(entry.clone());
        }
        Some(session)
    }
}

/// Build a session from a starter routine by id.
pub fn routine_session(
    routine_id: &str,
    day_index: usize,
    date: &str,
    id: impl Into<String>,
) -> Option<Session> {
    starter_routine(routine_id)?.session(day_index, date, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::seed_catalog;

    #[test]
    fn starter_routines_loadable_and_seed_backed() {
        let routines = starter_routines();
        assert!(routines.len() >= 4);
        for expected in ["push-pull-legs", "upper-lower", "full-body", "five-by-five"] {
            assert!(
                routines.iter().any(|r| r.id == expected),
                "missing {expected}"
            );
        }
        let cat = seed_catalog();
        for r in &routines {
            assert!(!r.days.is_empty(), "{} has no days", r.id);
            for d in &r.days {
                assert!(!d.exercises.is_empty(), "{} day {} empty", r.id, d.title);
                for e in &d.exercises {
                    assert!(
                        cat.iter().any(|c| c.id == e.exercise_id),
                        "{} uses {} which is not in the seed catalogue",
                        r.id,
                        e.exercise_id
                    );
                    assert_ne!(e.sets, [] as [xh_model::model::WorkoutSet; 0]);
                }
            }
        }
        // 5x5 really is five sets of five.
        let f = starter_routine("five-by-five").expect("5x5");
        let squat = f.days[0]
            .exercises
            .iter()
            .find(|e| e.exercise_id == "squat")
            .expect("squat");
        assert_eq!(squat.sets.len(), 5);
        assert!(squat.sets.iter().all(|s| s.reps == Some(5)));
    }

    #[test]
    fn routine_session_builds_guided_ready_session() {
        let s = routine_session("push-pull-legs", 0, "2026-12-30", "sess-1").expect("session");
        assert_eq!(s.id, "sess-1");
        assert_eq!(s.date, "2026-12-30");
        assert!(s.title.contains("Push"));
        let total_sets: usize = s.blocks[0].exercises.iter().map(|e| e.sets.len()).sum();
        assert_eq!(s.ordered_locations().len(), total_sets);
        assert!(routine_session("nope", 0, "2026-12-30", "x").is_none());
        assert!(routine_session("push-pull-legs", 99, "2026-12-30", "x").is_none());
    }
}
