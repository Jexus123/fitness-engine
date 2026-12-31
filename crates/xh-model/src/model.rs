use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Muscle {
    Chest,
    Back,
    Shoulders,
    Biceps,
    Triceps,
    Forearms,
    Abs,
    Obliques,
    Quads,
    Hamstrings,
    Glutes,
    Calves,
    Adductors,
    Neck,
    FullBody,
    Cardio,
    Other,
}

impl Muscle {
    pub fn as_str(&self) -> &'static str {
        match self {
            Muscle::Chest => "chest",
            Muscle::Back => "back",
            Muscle::Shoulders => "shoulders",
            Muscle::Biceps => "biceps",
            Muscle::Triceps => "triceps",
            Muscle::Forearms => "forearms",
            Muscle::Abs => "abs",
            Muscle::Obliques => "obliques",
            Muscle::Quads => "quads",
            Muscle::Hamstrings => "hamstrings",
            Muscle::Glutes => "glutes",
            Muscle::Calves => "calves",
            Muscle::Adductors => "adductors",
            Muscle::Neck => "neck",
            Muscle::FullBody => "full_body",
            Muscle::Cardio => "cardio",
            Muscle::Other => "other",
        }
    }

    /// Tolerant mapping from catalogue strings (openGym/ExerciseDB style,
    /// e.g. "pectorals", "upper back", "body weight") onto canonical muscles.
    pub fn from_loose(s: &str) -> Muscle {
        let t = s.trim().to_lowercase().replace('_', " ");
        let has = |needle: &str| t.contains(needle);
        if has("pector") || has("chest") {
            Muscle::Chest
        } else if has("lat") || has("back") || has("traps") || has("rhomboid") {
            Muscle::Back
        } else if has("delt") || has("shoulder") {
            Muscle::Shoulders
        } else if has("bicep") {
            Muscle::Biceps
        } else if has("tricep") {
            Muscle::Triceps
        } else if has("forearm") {
            Muscle::Forearms
        } else if has("oblique") {
            Muscle::Obliques
        } else if has("abs") || has("abdominal") || has("core") {
            Muscle::Abs
        } else if has("quad") {
            Muscle::Quads
        } else if has("hamstring") || has("bicep femoris") {
            Muscle::Hamstrings
        } else if has("glute") {
            Muscle::Glutes
        } else if has("calf") || has("calves") || has("soleus") || has("gastroc") {
            Muscle::Calves
        } else if has("adductor") || has("groin") || has("inner thigh") {
            Muscle::Adductors
        } else if has("neck") {
            Muscle::Neck
        } else if has("cardio") || has("cardiovascular") {
            Muscle::Cardio
        } else if has("full body") || has("fullbody") || t == "body" {
            Muscle::FullBody
        } else {
            Muscle::Other
        }
    }

    pub fn is_lower_body(&self) -> bool {
        matches!(
            self,
            Muscle::Quads
                | Muscle::Hamstrings
                | Muscle::Glutes
                | Muscle::Calves
                | Muscle::Adductors
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Equipment {
    BodyWeight,
    Dumbbell,
    Barbell,
    Machine,
    Cable,
    Kettlebell,
    Band,
    Other(String),
}

impl Equipment {
    pub fn as_str(&self) -> &str {
        match self {
            Equipment::BodyWeight => "body_weight",
            Equipment::Dumbbell => "dumbbell",
            Equipment::Barbell => "barbell",
            Equipment::Machine => "machine",
            Equipment::Cable => "cable",
            Equipment::Kettlebell => "kettlebell",
            Equipment::Band => "band",
            Equipment::Other(s) => s.as_str(),
        }
    }

    pub fn from_loose(s: &str) -> Equipment {
        let t = s.trim().to_lowercase().replace('_', " ");
        if t.contains("body weight") || t.contains("bodyweight") || t.is_empty() {
            Equipment::BodyWeight
        } else if t.contains("dumbbell") {
            Equipment::Dumbbell
        } else if t.contains("barbell") || t.contains("ez bar") {
            Equipment::Barbell
        } else if t.contains("kettlebell") {
            Equipment::Kettlebell
        } else if t.contains("cable") {
            Equipment::Cable
        } else if t.contains("band") || t.contains("resistance") {
            Equipment::Band
        } else if t.contains("machine") || t.contains("smith") || t.contains("sled") {
            Equipment::Machine
        } else {
            Equipment::Other(s.trim().to_string())
        }
    }
}

/// A media reference for an exercise (image, animation or clip).
/// The engine stores references only; the media files themselves are
/// hosted/served by reference (e.g. an openGym checkout's
/// catalogue/media/ tree) and are never bundled into this binary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaRef {
    /// "image" | "animation" | "video" | "still" | "clip"
    pub kind: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl MediaRef {
    pub fn new(kind: impl Into<String>, url: impl Into<String>) -> Self {
        MediaRef {
            kind: kind.into(),
            url: url.into(),
            width: None,
            label: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exercise {
    pub id: String,
    pub name: String,
    pub primary: Muscle,
    pub secondary: Vec<Muscle>,
    pub equipment: Equipment,
    #[serde(default)]
    pub body_part: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub instructions: Vec<String>,
    #[serde(default)]
    pub custom: bool,
    /// Local media reference (relative path or URL) for image/animation.
    /// The engine stores the reference only; media itself is not bundled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_ref: Option<String>,
    /// Media references (still image, animation, clip), by reference only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<MediaRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetKind {
    Warmup,
    Working,
    Drop,
    RestPause,
    Timed,
    Cardio,
}

impl SetKind {
    pub fn is_hard_set(&self) -> bool {
        matches!(self, SetKind::Working | SetKind::Drop | SetKind::RestPause)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkoutSet {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_kg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_sec: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpe: Option<f64>,
    /// Reps in reserve (0 = to failure, 3 = three reps left), guided-mode effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rir: Option<f64>,
    pub kind: SetKind,
    #[serde(default)]
    pub done: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl WorkoutSet {
    pub fn working(weight_kg: f64, reps: u32) -> Self {
        WorkoutSet {
            weight_kg: Some(weight_kg),
            reps: Some(reps),
            duration_sec: None,
            distance_m: None,
            rpe: None,
            rir: None,
            kind: SetKind::Working,
            done: false,
            notes: String::new(),
        }
    }
    pub fn bodyweight(reps: u32) -> Self {
        WorkoutSet {
            weight_kg: None,
            reps: Some(reps),
            duration_sec: None,
            distance_m: None,
            rpe: None,
            rir: None,
            kind: SetKind::Working,
            done: false,
            notes: String::new(),
        }
    }
    pub fn warmup(weight_kg: f64, reps: u32) -> Self {
        let mut s = WorkoutSet::working(weight_kg, reps);
        s.kind = SetKind::Warmup;
        s
    }
    pub fn tonnage(&self) -> f64 {
        self.weight_kg.unwrap_or(0.0) * self.reps.unwrap_or(0) as f64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ExecutionMode {
    Sequential,
    Parallel,
    Circuit { rounds: u32 },
    Amrap,
    Emom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExerciseEntry {
    pub exercise_id: String,
    pub name: String,
    pub sets: Vec<WorkoutSet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest_sec: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub name: String,
    pub mode: ExecutionMode,
    pub exercises: Vec<ExerciseEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Optional on input: POST /api/sessions without an id gets a
    /// server-generated one (v0.10 item 23).
    #[serde(default)]
    pub id: String,
    pub title: String,
    /// YYYY-MM-DD
    pub date: String,
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub completed: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetLocation {
    pub block: usize,
    pub exercise: usize,
    pub set: usize,
}

impl Session {
    pub fn new(id: impl Into<String>, title: impl Into<String>, date: impl Into<String>) -> Self {
        Session {
            id: id.into(),
            title: title.into(),
            date: date.into(),
            blocks: Vec::new(),
            completed: false,
            notes: String::new(),
        }
    }

    pub fn add_block(&mut self, name: impl Into<String>, mode: ExecutionMode) -> usize {
        self.blocks.push(Block {
            name: name.into(),
            mode,
            exercises: Vec::new(),
        });
        self.blocks.len() - 1
    }

    pub fn add_exercise(
        &mut self,
        block: usize,
        exercise_id: impl Into<String>,
        name: impl Into<String>,
        sets: Vec<WorkoutSet>,
    ) -> usize {
        self.blocks[block].exercises.push(ExerciseEntry {
            exercise_id: exercise_id.into(),
            name: name.into(),
            sets,
            rest_sec: None,
        });
        self.blocks[block].exercises.len() - 1
    }

    pub fn get_set_mut(&mut self, loc: SetLocation) -> Option<&mut WorkoutSet> {
        self.blocks
            .get_mut(loc.block)
            .and_then(|b| b.exercises.get_mut(loc.exercise))
            .and_then(|e| e.sets.get_mut(loc.set))
    }

    pub fn get_set(&self, loc: SetLocation) -> Option<&WorkoutSet> {
        self.blocks
            .get(loc.block)
            .and_then(|b| b.exercises.get(loc.exercise))
            .and_then(|e| e.sets.get(loc.set))
    }

    /// Sets in the order they should be performed.
    /// Sequential: finish one exercise, then the next (openGym straight sets).
    /// Parallel/Circuit: alternate one set per exercise (supersets, circuits).
    pub fn ordered_locations(&self) -> Vec<SetLocation> {
        let mut out = Vec::new();
        for (bi, block) in self.blocks.iter().enumerate() {
            match block.mode {
                ExecutionMode::Parallel | ExecutionMode::Circuit { .. } => {
                    let max_sets = block
                        .exercises
                        .iter()
                        .map(|e| e.sets.len())
                        .max()
                        .unwrap_or(0);
                    for set_idx in 0..max_sets {
                        for (ei, ex) in block.exercises.iter().enumerate() {
                            if set_idx < ex.sets.len() {
                                out.push(SetLocation {
                                    block: bi,
                                    exercise: ei,
                                    set: set_idx,
                                });
                            }
                        }
                    }
                }
                _ => {
                    for (ei, ex) in block.exercises.iter().enumerate() {
                        for si in 0..ex.sets.len() {
                            out.push(SetLocation {
                                block: bi,
                                exercise: ei,
                                set: si,
                            });
                        }
                    }
                }
            }
        }
        out
    }

    pub fn hard_sets(&self) -> u32 {
        self.blocks
            .iter()
            .flat_map(|b| b.exercises.iter())
            .flat_map(|e| e.sets.iter())
            .filter(|s| s.kind.is_hard_set())
            .count() as u32
    }

    pub fn total_tonnage(&self) -> f64 {
        self.blocks
            .iter()
            .flat_map(|b| b.exercises.iter())
            .flat_map(|e| e.sets.iter())
            .filter(|s| s.kind.is_hard_set())
            .map(WorkoutSet::tonnage)
            .sum()
    }

    /// Move this session to another date (history fixing: log/edit/move).
    /// Returns false and leaves the session unchanged for an invalid date.
    pub fn reschedule(&mut self, date: &str) -> bool {
        if date_to_day_number(date).is_none() {
            return false;
        }
        self.date = date.to_string();
        true
    }

    /// Delete one set. Returns false when the location does not exist.
    pub fn delete_set(&mut self, loc: SetLocation) -> bool {
        let Some(block) = self.blocks.get_mut(loc.block) else {
            return false;
        };
        let Some(entry) = block.exercises.get_mut(loc.exercise) else {
            return false;
        };
        if loc.set >= entry.sets.len() {
            return false;
        }
        entry.sets.remove(loc.set);
        true
    }

    /// Copy one set onto another set's weight/reps (guided-mode "copy set").
    pub fn copy_set(&mut self, from: SetLocation, to: SetLocation) -> bool {
        let Some(src) = self.get_set(from).cloned() else {
            return false;
        };
        let Some(dst) = self.get_set_mut(to) else {
            return false;
        };
        dst.weight_kg = src.weight_kg;
        dst.reps = src.reps;
        dst.duration_sec = src.duration_sec;
        dst.distance_m = src.distance_m;
        true
    }

    pub fn is_complete(&self) -> bool {
        let mut any = false;
        let mut all_done = true;
        for b in &self.blocks {
            for e in &b.exercises {
                for s in &e.sets {
                    any = true;
                    if !s.done {
                        all_done = false;
                    }
                }
            }
        }
        any && all_done
    }
}

/// Days since 1970-01-01 for a YYYY-MM-DD date (Howard Hinnant's algorithm).
pub fn date_to_day_number(date: &str) -> Option<i64> {
    let parts: Vec<&str> = date.trim().split('-').collect();
    if parts.len() != 3 {
        return None;
    }
    let y: i64 = parts[0].parse().ok()?;
    let m: i64 = parts[1].parse().ok()?;
    let d: i64 = parts[2].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let yy = if m <= 2 { y - 1 } else { y };
    let era = if yy >= 0 { yy } else { yy - 399 } / 400;
    let yoe = yy - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// Weekday for YYYY-MM-DD, Monday = 1 .. Sunday = 7.
pub fn date_weekday(date: &str) -> Option<u8> {
    let days = date_to_day_number(date)?;
    // 1970-01-01 was a Thursday (= 4 with Mon=1).
    Some((((days + 3).rem_euclid(7)) + 1) as u8)
}

/// Inverse of `date_to_day_number`: days since 1970-01-01 -> YYYY-MM-DD
/// (Howard Hinnant's civil-from-days algorithm).
pub fn day_number_to_date(days: i64) -> String {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

/// How the next session is chosen: a weekday routine (openGym) or a rotation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    Weekday(BTreeMap<u8, String>),
    Rotation(Vec<String>),
}

impl Schedule {
    pub fn resolve(&self, date: &str, rotation_index: usize) -> Option<String> {
        match self {
            Schedule::Weekday(map) => {
                let wd = date_weekday(date)?;
                map.get(&wd).cloned()
            }
            Schedule::Rotation(items) => {
                if items.is_empty() {
                    None
                } else {
                    Some(items[rotation_index % items.len()].clone())
                }
            }
        }
    }
}

/// One day's logged activity (ring inputs). Shared by the strength
/// rings engine and the health importers, so it lives in `xh-model`
/// and neither domain crate depends on the other (item 31).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DayActivity {
    /// Calendar date `YYYY-MM-DD`.
    pub date: String,
    /// Move-ring energy in kcal.
    #[serde(default)]
    pub move_kcal: f64,
    /// Exercise-ring minutes.
    #[serde(default)]
    pub exercise_min: f64,
    /// Stand-ring hours.
    #[serde(default)]
    pub stand_hours: f64,
    /// Step count for the day.
    #[serde(default)]
    pub steps: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekday_known_date() {
        // 2026-12-30 is a Wednesday.
        assert_eq!(date_weekday("2026-12-30"), Some(3));
        assert_eq!(date_weekday("1970-01-01"), Some(4));
    }

    #[test]
    fn schedule_rotation_and_weekday() {
        let rot = Schedule::Rotation(vec!["A".into(), "B".into(), "C".into()]);
        assert_eq!(rot.resolve("2026-12-30", 4), Some("B".to_string()));
        let mut m = BTreeMap::new();
        m.insert(3u8, "Push".to_string());
        let wd = Schedule::Weekday(m);
        assert_eq!(wd.resolve("2026-12-30", 0), Some("Push".to_string()));
        assert_eq!(wd.resolve("2026-12-31", 0), None);
    }

    #[test]
    fn day_number_roundtrips_and_session_fixes() {
        for date in ["1970-01-01", "2026-12-30", "2024-02-29", "2000-01-01"] {
            let n = date_to_day_number(date).expect("valid date");
            assert_eq!(day_number_to_date(n), date);
        }
        let mut s = Session::new("s1", "Push", "2026-12-30");
        let b = s.add_block("Main", ExecutionMode::Sequential);
        s.add_exercise(
            b,
            "bench-press",
            "Bench Press",
            vec![WorkoutSet::working(80.0, 8), WorkoutSet::working(80.0, 8)],
        );
        assert!(s.reschedule("2026-12-29"));
        assert_eq!(s.date, "2026-12-29");
        assert!(!s.reschedule("not-a-date"));
        assert_eq!(s.date, "2026-12-29");
        assert!(s.copy_set(
            SetLocation {
                block: 0,
                exercise: 0,
                set: 0
            },
            SetLocation {
                block: 0,
                exercise: 0,
                set: 1
            }
        ));
        assert!(s.delete_set(SetLocation {
            block: 0,
            exercise: 0,
            set: 1
        }));
        assert_eq!(s.blocks[0].exercises[0].sets.len(), 1);
        assert!(!s.delete_set(SetLocation {
            block: 9,
            exercise: 0,
            set: 0
        }));
    }

    #[test]
    fn superset_order_alternates_sets() {
        let mut s = Session::new("s1", "Push", "2026-12-30");
        let b = s.add_block("Superset A", ExecutionMode::Parallel);
        s.add_exercise(
            b,
            "row",
            "DB Row",
            vec![WorkoutSet::working(30.0, 10), WorkoutSet::working(30.0, 10)],
        );
        s.add_exercise(
            b,
            "lat",
            "Lateral Raise",
            vec![WorkoutSet::working(12.5, 15), WorkoutSet::working(12.5, 15)],
        );
        let order = s.ordered_locations();
        let ids: Vec<&str> = order
            .iter()
            .map(|l| s.blocks[l.block].exercises[l.exercise].exercise_id.as_str())
            .collect();
        assert_eq!(ids, vec!["row", "lat", "row", "lat"]);
    }
}
