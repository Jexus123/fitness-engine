use super::{dedup_ext, valid_ts};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MentalAssessment {
    #[serde(default)]
    pub id: String,
    /// "gad7" | "phq9"
    pub kind: String,
    pub taken_at: String,
    pub answers: Vec<u8>,
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub band: String,
    /// PHQ-9 item 9 (thoughts of self-harm) above 0: true on the stored
    /// record and on every serialisation, so any client can surface it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub safety_flag: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub safety_message: String,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default)]
    pub note: String,
}

pub(crate) fn is_false(b: &bool) -> bool {
    !*b
}

/// Crisis resources shown whenever a PHQ-9 item 9 is above 0 (Nigeria).
///
/// Item 33 (MHL-01): the brief named this number "MANI 0800 800 2000"
/// and the code previously said SURPIN. Verified against the
/// organisation's own site: 0800 800 2000 is operated by She Writes
/// Woman (Safe Place Nigeria), so that is the one wording used
/// everywhere (core, server, MCP).
pub const PHQ9_SAFETY_MESSAGE: &str = "If you are thinking about hurting yourself, please reach out now. Nigeria: She Writes Woman (Safe Place Nigeria) 0800 800 2000 (free), emergency 112. Elsewhere: your local emergency number. If you can, tell a trusted person near you right away.";

/// Crisis lines by locale (MHL-01): (country code, line). The NG row
/// is the verified [`PHQ9_SAFETY_MESSAGE`] wording; the US row is the
/// 988 Suicide & Crisis Lifeline.
pub const CRISIS_LINES: &[(&str, &str)] = &[
    (
        "NG",
        "Nigeria: She Writes Woman (Safe Place Nigeria) 0800 800 2000 (free), emergency 112",
    ),
    ("GH", "Ghana: emergency 112 — ask for an ambulance/police now"),
    ("KE", "Kenya: emergency 112 / 999 — ask for help now"),
    (
        "ZA",
        "South Africa: emergency 112 (mobile) / 10177, SADAG Suicide Crisis Line 0800 567 567 (free)",
    ),
    (
        "UK",
        "United Kingdom: emergency 999, Samaritans 116 123 (free, 24 hours)",
    ),
    (
        "US",
        "United States: emergency 911, call or text 988 (Suicide & Crisis Lifeline)",
    ),
];

/// Crisis line for a locale code (case-insensitive: "ng", "NG", ...).
pub fn crisis_line_for_locale(locale: &str) -> Option<&'static str> {
    let want = locale.trim().to_ascii_uppercase();
    CRISIS_LINES
        .iter()
        .find(|(code, _)| *code == want)
        .map(|(_, line)| *line)
}

impl MentalAssessment {
    /// True = PHQ-9 with item 9 (index 8) answered above 0.
    pub fn phq9_item9_positive(&self) -> bool {
        self.kind == "phq9" && self.answers.get(8).copied().unwrap_or(0) > 0
    }
    pub fn dedup_key(&self) -> String {
        dedup_ext(
            &self.source,
            self.external_id.as_deref(),
            &format!(
                "assessment|{}|{}|{}",
                self.kind,
                self.taken_at,
                self.answers
                    .iter()
                    .map(std::string::ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        )
    }
}

pub fn assessment_band(kind: &str, total: u32) -> String {
    // PHQ-9 bands (Kroenke 2001): 0-4 minimal, 5-9 mild, 10-14 moderate,
    // 15-19 moderately severe, 20-27 severe. GAD-7: 0-4 minimal, 5-9 mild,
    // 10-14 moderate, 15-21 severe.
    if kind == "phq9" {
        return match total {
            0..=4 => "minimal screening range".into(),
            5..=9 => "mild screening range".into(),
            10..=14 => "moderate screening range".into(),
            15..=19 => "moderately severe screening range".into(),
            _ => "severe screening range".into(),
        };
    }
    match total {
        0..=4 => "minimal screening range".into(),
        5..=9 => "mild screening range".into(),
        10..=14 => "moderate screening range".into(),
        _ => "severe screening range".into(),
    }
}

/// Validate a GAD-7 (7 items) or PHQ-9 (9 items) record; each answer 0..=3.
/// Total and band are recomputed here. Wording is screening-only.
pub fn validate_assessment(mut a: MentalAssessment) -> Result<MentalAssessment, String> {
    a.kind = a.kind.trim().to_lowercase().replace('-', "");
    let need = match a.kind.as_str() {
        "gad7" => 7,
        "phq9" => 9,
        _ => return Err("kind must be gad7 or phq9".into()),
    };
    if !valid_ts(&a.taken_at) {
        return Err("taken_at must be an ISO 8601 date-time".into());
    }
    if a.answers.len() != need {
        return Err(format!(
            "{} needs {} answers, got {}",
            a.kind,
            need,
            a.answers.len()
        ));
    }
    if a.answers.iter().any(|x| *x > 3) {
        return Err("each answer must be 0..=3".into());
    }
    a.total = a.answers.iter().map(|x| *x as u32).sum();
    a.band = assessment_band(&a.kind, a.total);
    if a.phq9_item9_positive() {
        a.safety_flag = true;
        a.safety_message = PHQ9_SAFETY_MESSAGE.into();
    } else {
        a.safety_flag = false;
        a.safety_message = String::new();
    }
    a.note = if a.note.trim().is_empty() {
        "screening questionnaire score — not a diagnosis".into()
    } else {
        a.note.trim().to_string()
    };
    a.source = a.source.trim().to_string();
    Ok(a)
}
