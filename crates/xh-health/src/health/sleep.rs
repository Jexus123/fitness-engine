use super::*;
use crate::auth::sha256_hex;
use xh_model::model::{date_to_day_number, date_weekday, day_number_to_date};
use xh_strength::rings::DayActivity;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SleepStageKind {
    InBed,
    Awake,
    Core,
    Deep,
    Rem,
    Unspecified,
    Unknown,
}

impl SleepStageKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            SleepStageKind::InBed => "in_bed",
            SleepStageKind::Awake => "awake",
            SleepStageKind::Core => "core",
            SleepStageKind::Deep => "deep",
            SleepStageKind::Rem => "rem",
            SleepStageKind::Unspecified => "unspecified",
            SleepStageKind::Unknown => "unknown",
        }
    }
    pub fn from_canonical(s: &str) -> SleepStageKind {
        match s
            .trim()
            .to_lowercase()
            .replace(' ', "_")
            .replace('-', "_")
            .as_str()
        {
            "in_bed" | "inbed" => SleepStageKind::InBed,
            "awake" => SleepStageKind::Awake,
            "core" | "asleep_core" | "light" => SleepStageKind::Core,
            "deep" | "asleep_deep" => SleepStageKind::Deep,
            "rem" | "asleep_rem" => SleepStageKind::Rem,
            "unspecified" | "asleep" | "asleep_unspecified" => SleepStageKind::Unspecified,
            _ => SleepStageKind::Unknown,
        }
    }
    pub fn is_asleep(&self) -> bool {
        matches!(
            self,
            SleepStageKind::Core
                | SleepStageKind::Deep
                | SleepStageKind::Rem
                | SleepStageKind::Unspecified
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SleepStage {
    pub stage: SleepStageKind,
    pub start_at: String,
    pub end_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SleepSession {
    #[serde(default)]
    pub id: String,
    pub start_at: String,
    pub end_at: String,
    #[serde(default)]
    pub stages: Vec<SleepStage>,
    /// v0.8: true for daytime naps; naps are excluded from nightly sleep scores.
    #[serde(default)]
    pub is_nap: bool,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub note: String,
}

impl SleepSession {
    pub fn dedup_key(&self) -> String {
        if let Some(ext) = &self.external_id {
            if !ext.trim().is_empty() {
                return format!(
                    "ext:{}:{}",
                    if self.source.is_empty() {
                        "unknown"
                    } else {
                        &self.source
                    },
                    sha256_hex(ext.as_bytes())
                );
            }
        }
        sha256_hex(
            format!(
                "{}|{}|{}|{}|{}",
                self.start_at,
                self.end_at,
                self.source,
                self.stages.len(),
                self.is_nap
            )
            .as_bytes(),
        )
    }

    pub fn minutes_for(&self, kinds: &[SleepStageKind]) -> f64 {
        let mut total = 0.0;
        for st in &self.stages {
            if kinds.contains(&st.stage) {
                if let (Some(a), Some(b)) =
                    (parse_timestamp(&st.start_at), parse_timestamp(&st.end_at))
                {
                    total += ((b - a).max(0) as f64) / 60.0;
                }
            }
        }
        total
    }

    /// Minutes asleep: sum of asleep stages, or the whole session span when
    /// no stages were recorded.
    pub fn asleep_minutes(&self) -> f64 {
        let staged = self.minutes_for(&[
            SleepStageKind::Core,
            SleepStageKind::Deep,
            SleepStageKind::Rem,
            SleepStageKind::Unspecified,
        ]);
        if staged > 0.0 {
            return staged;
        }
        match (
            parse_timestamp(&self.start_at),
            parse_timestamp(&self.end_at),
        ) {
            (Some(a), Some(b)) if b > a => (b - a) as f64 / 60.0,
            _ => 0.0,
        }
    }
    pub fn deep_minutes(&self) -> f64 {
        self.minutes_for(&[SleepStageKind::Deep])
    }
    pub fn rem_minutes(&self) -> f64 {
        self.minutes_for(&[SleepStageKind::Rem])
    }
    pub fn core_minutes(&self) -> f64 {
        self.minutes_for(&[SleepStageKind::Core])
    }
    pub fn awake_minutes(&self) -> f64 {
        self.minutes_for(&[SleepStageKind::Awake])
    }
    /// Asleep minutes / time in bed (in-bed span if present, else session span).
    pub fn efficiency(&self) -> Option<f64> {
        let in_bed = self.minutes_for(&[SleepStageKind::InBed]);
        let span = if in_bed > 0.0 {
            in_bed
        } else {
            match (
                parse_timestamp(&self.start_at),
                parse_timestamp(&self.end_at),
            ) {
                (Some(a), Some(b)) if b > a => (b - a) as f64 / 60.0,
                _ => 0.0,
            }
        };
        if span > 0.0 {
            Some((self.asleep_minutes() / span).clamp(0.0, 1.0))
        } else {
            None
        }
    }
}

pub fn validate_sleep_session(mut s: SleepSession) -> Result<SleepSession, String> {
    if !valid_timestamp(&s.start_at) || !valid_timestamp(&s.end_at) {
        return Err("sleep session start_at/end_at must be ISO 8601 date-times".to_string());
    }
    let (a, b) = (
        parse_timestamp(&s.start_at).unwrap(),
        parse_timestamp(&s.end_at).unwrap(),
    );
    if b <= a {
        return Err("sleep end_at must be after start_at".to_string());
    }
    if (b - a) > 48 * 3600 {
        return Err("sleep session longer than 48 hours".to_string());
    }
    for st in &s.stages {
        if !valid_timestamp(&st.start_at) || !valid_timestamp(&st.end_at) {
            return Err("sleep stage timestamps must be ISO 8601 date-times".to_string());
        }
        if parse_timestamp(&st.end_at) < parse_timestamp(&st.start_at) {
            return Err("sleep stage end_at is before its start_at".to_string());
        }
    }
    s.stages.sort_by(|x, y| x.start_at.cmp(&y.start_at));
    s.source = s.source.trim().to_string();
    Ok(s)
}

// ---------------- health workouts ----------------

