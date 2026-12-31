use super::time::valid_timestamp;
use super::{
    canonical_activity_type, kind_from_external, parse_timestamp, timestamp_date, validate_sample,
    validate_sleep_session, validate_workout, HealthKind, HealthSample, HealthWorkout,
    SleepSession, SleepStage, SleepStageKind,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use xh_model::model::date_to_day_number;
use xh_model::model::DayActivity;
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct AppleHealthImport {
    pub samples: Vec<HealthSample>,
    pub sleep_sessions: Vec<SleepSession>,
    pub workouts: Vec<HealthWorkout>,
    pub activity_summaries: Vec<DayActivity>,
    pub skipped_types: BTreeMap<String, u64>,
    pub skipped_records: u64,
}

/// "2026-08-04 08:12:31 -0400" -> "2026-08-04T08:12:31-04:00".
/// Already-ISO inputs pass through trimmed.
pub fn apple_date_to_iso(s: &str) -> String {
    let t = s.trim();
    if t.len() < 19 {
        return t.to_string();
    }
    let mut out = format!("{}T{}", &t[..10], &t[11..19]);
    let rest = t[19..].trim();
    if rest == "Z" || rest == "z" {
        out.push('Z');
    } else if (rest.starts_with('+') || rest.starts_with('-')) && rest.len() >= 5 {
        let digits: String = rest[1..].chars().filter(char::is_ascii_digit).collect();
        if digits.len() >= 4 {
            let _ = write!(out, "{}{}:{}", &rest[..1], &digits[..2], &digits[2..4]);
        } else {
            out.push_str(rest);
        }
    }
    out
}

pub(crate) fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

pub(crate) struct XmlTag {
    name: String,
    attrs: BTreeMap<String, String>,
    closing: bool,
    self_closing: bool,
}

pub(crate) fn parse_attrs(s: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let start = i;
        while i < chars.len() && chars[i] != '=' && !chars[i].is_whitespace() {
            i += 1;
        }
        let key: String = chars[start..i].iter().collect();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i < chars.len() && chars[i] == '=' {
            i += 1;
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                let q = chars[i];
                i += 1;
                let vstart = i;
                while i < chars.len() && chars[i] != q {
                    i += 1;
                }
                let val: String = chars[vstart..i].iter().collect();
                if i < chars.len() {
                    i += 1;
                }
                if !key.is_empty() {
                    map.insert(key, xml_unescape(&val));
                }
            }
        } else if !key.is_empty() {
            map.insert(key, String::new());
        }
    }
    map
}

pub(crate) fn xml_tags(xml: &str) -> Vec<XmlTag> {
    let bytes = xml.as_bytes();
    let mut tags = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        // find closing '>' respecting quotes
        let mut j = i + 1;
        let (mut in_s, mut in_d) = (false, false);
        while j < bytes.len() {
            match bytes[j] {
                b'\'' if !in_d => in_s = !in_s,
                b'"' if !in_s => in_d = !in_d,
                b'>' if !in_s && !in_d => break,
                _ => {}
            }
            j += 1;
        }
        if j >= bytes.len() {
            break;
        }
        let inner = xml[i + 1..j].trim();
        i = j + 1;
        if inner.is_empty() || inner.starts_with('?') || inner.starts_with('!') {
            continue;
        }
        let closing = inner.starts_with('/');
        let body = if closing { inner[1..].trim() } else { inner };
        let self_closing = !closing && body.ends_with('/');
        let body = if self_closing {
            body[..body.len() - 1].trim()
        } else {
            body
        };
        let mut split = body.splitn(2, |c: char| c.is_whitespace());
        let name = split.next().unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        let rest = split.next().unwrap_or("");
        tags.push(XmlTag {
            name,
            attrs: parse_attrs(rest),
            closing,
            self_closing,
        });
    }
    tags
}

#[derive(Clone)]
pub(crate) struct RawStage {
    stage: SleepStageKind,
    start_at: String,
    end_at: String,
    source: String,
}

#[derive(Clone)]
pub(crate) struct BpPart {
    systolic: bool,
    value: f64,
    start_at: String,
    end_at: String,
    source: String,
    unit: String,
    raw_value: String,
}

impl BpPart {
    fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            if self.systolic { "sys" } else { "dia" },
            self.start_at,
            self.source,
            self.raw_value
        )
    }
}

pub(crate) struct WorkoutBuilder {
    attrs: BTreeMap<String, String>,
    avg_hr: Option<f64>,
    max_hr: Option<f64>,
    energy_kcal: Option<f64>,
    distance_m: Option<f64>,
}

pub(crate) fn attr<'a>(attrs: &'a BTreeMap<String, String>, key: &str) -> &'a str {
    attrs.get(key).map_or("", std::string::String::as_str)
}

/// Parse an Apple Health `export.xml` document (already loaded as text).
/// Handles Record quantity/category rows, blood-pressure Correlations,
/// sleep-analysis stages (grouped into sessions), `MindfulSession` rows,
/// Workout elements with `WorkoutStatistics`, and `ActivitySummary` rows.
/// Types with no canonical mapping are counted in `skipped_types`, never
/// silently invented. Real exports can be hundreds of MB: callers should
/// feed this bounded chunks/files — the HTTP endpoint accepts the text the
/// client sends and reports counts; it does not claim to stream gigabytes.
pub fn parse_apple_health_xml(xml: &str) -> AppleHealthImport {
    let mut out = AppleHealthImport::default();
    let mut raw_stages: Vec<RawStage> = Vec::new();
    let mut bp_parts: Vec<BpPart> = Vec::new();
    let mut correlated_keys: BTreeSet<String> = BTreeSet::new();
    let mut correlation: Option<(BTreeMap<String, String>, Vec<BpPart>)> = None;
    let mut workout: Option<WorkoutBuilder> = None;

    let emit_bp = |out: &mut AppleHealthImport, part: &BpPart, pair: &BpPart, correlated: bool| {
        let (sys, dia) = if part.systolic {
            (part, pair)
        } else {
            (pair, part)
        };
        let ext = format!(
            "apple:bp:{}:{}:{}:{}:{}",
            sys.start_at,
            sys.source,
            sys.raw_value,
            dia.raw_value,
            if correlated { "corr" } else { "" }
        );
        let sample = HealthSample {
            id: String::new(),
            kind: HealthKind::BloodPressure,
            start_at: sys.start_at.clone(),
            end_at: Some(sys.end_at.clone()),
            value: sys.value,
            value2: Some(dia.value),
            unit: sys.unit.clone(),
            source: sys.source.clone(),
            external_id: Some(ext),
            note: String::new(),
        };
        match validate_sample(sample) {
            Ok(v) => out.samples.push(v),
            Err(_) => out.skipped_records += 1,
        }
    };

    for tag in xml_tags(xml) {
        match tag.name.as_str() {
            "Record" if !tag.closing => {
                let typ = attr(&tag.attrs, "type").to_string();
                let start_at = apple_date_to_iso(attr(&tag.attrs, "startDate"));
                let end_at = apple_date_to_iso(attr(&tag.attrs, "endDate"));
                let source = attr(&tag.attrs, "sourceName").to_string();
                let unit = attr(&tag.attrs, "unit").to_string();
                let raw_value = attr(&tag.attrs, "value").to_string();
                if typ.contains("BloodPressureSystolic") || typ.contains("BloodPressureDiastolic") {
                    if let Ok(v) = raw_value.trim().parse::<f64>() {
                        let part = BpPart {
                            systolic: typ.contains("Systolic"),
                            value: v,
                            start_at: start_at.clone(),
                            end_at: if end_at.is_empty() {
                                start_at.clone()
                            } else {
                                end_at
                            },
                            source,
                            unit,
                            raw_value: raw_value.clone(),
                        };
                        if let Some((_, parts)) = &mut correlation {
                            parts.push(part);
                        } else {
                            bp_parts.push(part);
                        }
                    } else {
                        out.skipped_records += 1;
                    }
                    continue;
                }
                if typ.contains("SleepAnalysis") {
                    let stage = match raw_value.as_str() {
                        v if v.contains("AsleepCore") || v.ends_with("Core") => {
                            SleepStageKind::Core
                        }
                        v if v.contains("AsleepDeep") || v.ends_with("Deep") => {
                            SleepStageKind::Deep
                        }
                        v if v.contains("AsleepREM") || v.contains("Rem") => SleepStageKind::Rem,
                        v if v.contains("Awake") => SleepStageKind::Awake,
                        v if v.contains("InBed") => SleepStageKind::InBed,
                        v if v.contains("Asleep") => SleepStageKind::Unspecified,
                        _ => SleepStageKind::Unknown,
                    };
                    if valid_timestamp(&start_at) && valid_timestamp(&end_at) {
                        raw_stages.push(RawStage {
                            stage,
                            start_at,
                            end_at,
                            source,
                        });
                    } else {
                        out.skipped_records += 1;
                    }
                    continue;
                }
                if typ.contains("MindfulSession") {
                    if let (Some(a), Some(b)) =
                        (parse_timestamp(&start_at), parse_timestamp(&end_at))
                    {
                        if b > a {
                            let ext = format!("apple:mindful:{start_at}:{end_at}:{source}");
                            let sample = HealthSample {
                                id: String::new(),
                                kind: HealthKind::MindfulMinutes,
                                start_at: start_at.clone(),
                                end_at: Some(end_at),
                                value: (b - a) as f64 / 60.0,
                                value2: None,
                                unit: "min".to_string(),
                                source,
                                external_id: Some(ext),
                                note: String::new(),
                            };
                            match validate_sample(sample) {
                                Ok(v) => out.samples.push(v),
                                Err(_) => out.skipped_records += 1,
                            }
                        }
                    }
                    continue;
                }
                let Some(kind) = kind_from_external("apple", &typ) else {
                    *out.skipped_types.entry(typ.clone()).or_insert(0) += 1;
                    continue;
                };
                let Ok(v) = raw_value.trim().parse::<f64>() else {
                    out.skipped_records += 1;
                    continue;
                };
                let end_eff = if end_at.is_empty() {
                    start_at.clone()
                } else {
                    end_at.clone()
                };
                let sample = HealthSample {
                    id: String::new(),
                    kind,
                    start_at: start_at.clone(),
                    end_at: Some(end_eff),
                    value: v,
                    value2: None,
                    unit: unit.clone(),
                    source: source.clone(),
                    external_id: Some(format!(
                        "apple:{typ}:{start_at}:{end_at}:{source}:{raw_value}:{unit}"
                    )),
                    note: String::new(),
                };
                match validate_sample(sample) {
                    Ok(v) => out.samples.push(v),
                    Err(_) => out.skipped_records += 1,
                }
            }
            "Correlation" => {
                if tag.closing {
                    if let Some((attrs, parts)) = correlation.take() {
                        let is_bp = attr(&attrs, "type").contains("BloodPressure");
                        if is_bp {
                            let sys = parts.iter().find(|p| p.systolic);
                            let dia = parts.iter().find(|p| !p.systolic);
                            if let (Some(s), Some(d)) = (sys, dia) {
                                correlated_keys.insert(s.key());
                                correlated_keys.insert(d.key());
                                emit_bp(&mut out, s, d, true);
                            } else {
                                out.skipped_records += 1;
                            }
                        }
                    }
                } else if !tag.self_closing {
                    correlation = Some((tag.attrs.clone(), Vec::new()));
                }
            }
            "Workout" => {
                if tag.closing {
                    if let Some(w) = workout.take() {
                        finish_workout(&mut out, &w);
                    }
                } else if tag.self_closing {
                    let w = WorkoutBuilder {
                        attrs: tag.attrs.clone(),
                        avg_hr: None,
                        max_hr: None,
                        energy_kcal: None,
                        distance_m: None,
                    };
                    finish_workout(&mut out, &w);
                } else {
                    workout = Some(WorkoutBuilder {
                        attrs: tag.attrs.clone(),
                        avg_hr: None,
                        max_hr: None,
                        energy_kcal: None,
                        distance_m: None,
                    });
                }
            }
            "WorkoutStatistics" if !tag.closing => {
                if let Some(w) = &mut workout {
                    let styp = attr(&tag.attrs, "type");
                    let unit = attr(&tag.attrs, "unit").to_string();
                    let num = |key: &str| attr(&tag.attrs, key).trim().parse::<f64>().ok();
                    if styp.contains("HeartRate") {
                        if w.avg_hr.is_none() {
                            w.avg_hr = num("average");
                        }
                        if w.max_hr.is_none() {
                            w.max_hr = num("maximum");
                        }
                    } else if styp.contains("ActiveEnergyBurned")
                        || styp.contains("TotalEnergyBurned")
                    {
                        if let Some(v) = num("sum") {
                            if let Ok(conv) = validate_sample(HealthSample {
                                id: String::new(),
                                kind: HealthKind::ActiveEnergy,
                                start_at: "2020-01-01T00:00:00Z".to_string(),
                                end_at: None,
                                value: v,
                                value2: None,
                                unit: unit.clone(),
                                source: String::new(),
                                external_id: None,
                                note: String::new(),
                            }) {
                                w.energy_kcal = Some(conv.value);
                            }
                        }
                    } else if styp.contains("Distance") {
                        if let Some(v) = num("sum") {
                            if let Ok(conv) = validate_sample(HealthSample {
                                id: String::new(),
                                kind: HealthKind::Distance,
                                start_at: "2020-01-01T00:00:00Z".to_string(),
                                end_at: None,
                                value: v,
                                value2: None,
                                unit: unit.clone(),
                                source: String::new(),
                                external_id: None,
                                note: String::new(),
                            }) {
                                w.distance_m = Some(conv.value);
                            }
                        }
                    }
                }
            }
            "ActivitySummary" if !tag.closing => {
                let date_raw = attr(&tag.attrs, "dateComponents");
                let date = if date_raw.len() >= 10 {
                    &date_raw[..10]
                } else {
                    attr(&tag.attrs, "startDate")
                };
                let date = timestamp_date(date).unwrap_or_else(|| date.to_string());
                let f = |key: &str| attr(&tag.attrs, key).trim().parse::<f64>().unwrap_or(0.0);
                if date_to_day_number(&date).is_some() {
                    out.activity_summaries.push(DayActivity {
                        date,
                        move_kcal: f("activeEnergyBurned"),
                        exercise_min: f("appleExerciseTime"),
                        stand_hours: f("appleStandHours"),
                        steps: 0,
                    });
                } else {
                    out.skipped_records += 1;
                }
            }
            name if !tag.closing
                && [
                    "Electrocardiogram",
                    "ECG",
                    "Audiogram",
                    "ClinicalRecord",
                    "VisionPrescription",
                    "Me",
                ]
                .contains(&name) =>
            {
                *out.skipped_types.entry(format!("<{name}>")).or_insert(0) += 1;
            }
            _ => {}
        }
    }
    if let Some(w) = workout.take() {
        finish_workout(&mut out, &w);
    }

    // Pair standalone systolic/diastolic rows (same start+source) that were
    // not already emitted through a Correlation.
    let mut used = vec![false; bp_parts.len()];
    for i in 0..bp_parts.len() {
        if used[i] || !bp_parts[i].systolic {
            continue;
        }
        if correlated_keys.contains(&bp_parts[i].key()) {
            used[i] = true;
            continue;
        }
        if let Some(j) = bp_parts
            .iter()
            .enumerate()
            .find(|(j, p)| {
                !used[*j]
                    && !p.systolic
                    && p.start_at == bp_parts[i].start_at
                    && p.source == bp_parts[i].source
            })
            .map(|(j, _)| j)
        {
            if correlated_keys.contains(&bp_parts[j].key()) {
                used[i] = true;
                used[j] = true;
                continue;
            }
            used[i] = true;
            used[j] = true;
            let (s, d) = (bp_parts[i].clone(), bp_parts[j].clone());
            emit_bp(&mut out, &s, &d, false);
        }
    }
    out.skipped_records += used.iter().filter(|u| !**u).count() as u64;

    // Group sleep stages into sessions: a new session starts when the next
    // stage begins more than 3 hours after the current group's last end.
    raw_stages.sort_by(|a, b| a.start_at.cmp(&b.start_at));
    let mut group: Vec<RawStage> = Vec::new();
    let flush = |group: &mut Vec<RawStage>, out: &mut AppleHealthImport| {
        if group.is_empty() {
            return;
        }
        let start_at = group
            .first()
            .map(|g| g.start_at.clone())
            .unwrap_or_default();
        let end_at = group
            .iter()
            .map(|s| s.end_at.clone())
            .max()
            .unwrap_or_else(|| start_at.clone());
        let source = group.first().map(|s| s.source.clone()).unwrap_or_default();
        let stages: Vec<SleepStage> = group
            .iter()
            .map(|s| SleepStage {
                stage: s.stage,
                start_at: s.start_at.clone(),
                end_at: s.end_at.clone(),
            })
            .collect();
        let session = SleepSession {
            id: String::new(),
            start_at,
            end_at,
            stages,
            source,
            is_nap: false,
            external_id: None,
            note: String::new(),
        };
        let mut session = session;
        session.external_id = Some(format!(
            "apple:sleep:{}:{}:{}",
            session.start_at,
            session.end_at,
            session.stages.len()
        ));
        if validate_sleep_session(session.clone()).is_ok() {
            out.sleep_sessions.push(session);
        } else {
            out.skipped_records += 1;
        }
        group.clear();
    };
    for st in raw_stages {
        let new_group = match group.last() {
            None => false,
            Some(last) => {
                let (a, b) = (parse_timestamp(&last.end_at), parse_timestamp(&st.start_at));
                matches!((a, b), (Some(x), Some(y)) if y > x + 3 * 3600)
            }
        };
        if new_group {
            flush(&mut group, &mut out);
        }
        group.push(st);
    }
    flush(&mut group, &mut out);
    out
}

pub(crate) fn finish_workout(out: &mut AppleHealthImport, w: &WorkoutBuilder) {
    let start_at = apple_date_to_iso(attr(&w.attrs, "startDate"));
    let end_at = apple_date_to_iso(attr(&w.attrs, "endDate"));
    if !valid_timestamp(&start_at) || !valid_timestamp(&end_at) {
        out.skipped_records += 1;
        return;
    }
    let activity_type = canonical_activity_type(attr(&w.attrs, "workoutActivityType"));
    let source = attr(&w.attrs, "sourceName").to_string();
    let mut distance_m = w.distance_m;
    if distance_m.is_none() {
        if let Ok(v) = attr(&w.attrs, "totalDistance").trim().parse::<f64>() {
            let unit = attr(&w.attrs, "totalDistanceUnit");
            if let Ok(conv) = validate_sample(HealthSample {
                id: String::new(),
                kind: HealthKind::Distance,
                start_at: "2020-01-01T00:00:00Z".to_string(),
                end_at: None,
                value: v,
                value2: None,
                unit: unit.to_string(),
                source: String::new(),
                external_id: None,
                note: String::new(),
            }) {
                distance_m = Some(conv.value);
            }
        }
    }
    let mut energy_kcal = w.energy_kcal;
    if energy_kcal.is_none() {
        if let Ok(v) = attr(&w.attrs, "totalEnergyBurned").trim().parse::<f64>() {
            let unit = attr(&w.attrs, "totalEnergyBurnedUnit");
            if let Ok(conv) = validate_sample(HealthSample {
                id: String::new(),
                kind: HealthKind::ActiveEnergy,
                start_at: "2020-01-01T00:00:00Z".to_string(),
                end_at: None,
                value: v,
                value2: None,
                unit: if unit.is_empty() {
                    "kcal".to_string()
                } else {
                    unit.to_string()
                },
                source: String::new(),
                external_id: None,
                note: String::new(),
            }) {
                energy_kcal = Some(conv.value);
            }
        }
    }
    let workout = HealthWorkout {
        id: String::new(),
        activity_type: if activity_type.is_empty() {
            "workout".to_string()
        } else {
            activity_type
        },
        start_at: start_at.clone(),
        end_at,
        source: source.clone(),
        external_id: Some(format!(
            "apple:workout:{}:{}:{}:{}",
            start_at,
            end_at_unused(&w.attrs),
            source,
            attr(&w.attrs, "workoutActivityType")
        )),
        energy_kcal,
        distance_m,
        avg_heart_rate_bpm: w.avg_hr,
        max_heart_rate_bpm: w.max_hr,
        rpe: None,
        note: String::new(),
    };
    match validate_workout(workout) {
        Ok(v) => out.workouts.push(v),
        Err(_) => out.skipped_records += 1,
    }
}

pub(crate) fn end_at_unused(attrs: &BTreeMap<String, String>) -> String {
    apple_date_to_iso(attr(attrs, "endDate"))
}

// ---------------- tests ----------------
