use super::longevity::age_at;
use super::{
    adherence, body_comp_trends, bp_protocol, correlations, coverage_score, cycle_analysis, daynum,
    evaluate_goals, glucose_tir, hearing_dose, lab_trends, latest_data_day, longevity,
    mobility_trends, personal_baselines, race_predictor, race_predictor_from_workouts, readiness,
    resting_hr_baseline, rule_insights, sleep_consistency, sleep_scores, sleep_vitals,
    training_load_with_context, Adherence, Baseline, BodyCompTrend, BpProtocol, Correlation,
    Coverage, CycleAnalysis, GlucoseTir, GoalStatus, HealthGoal, HearingDose, Insight, LabResult,
    LabTrend, LongevityReport, Medication, MedicationDose, MentalAssessment, MobilityTrend,
    RacePredictor, Readiness, SleepConsistency, SleepScore, SleepVitals, TrainingLoad,
};
use serde::Serialize;
use xh_health::health::{
    validate_sample, HealthCharacteristics, HealthSample, HealthWorkout, SleepSession,
};
use xh_model::model::day_number_to_date;
use xh_model::HealthError;
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InsightsReport {
    pub date: String,
    pub sleep_score_latest: Option<SleepScore>,
    pub sleep_scores: Vec<SleepScore>,
    pub sleep_consistency: SleepConsistency,
    pub baselines: Vec<Baseline>,
    pub readiness: Readiness,
    pub training_load: TrainingLoad,
    pub bp_protocol: BpProtocol,
    pub glucose: GlucoseTir,
    pub mobility: Vec<MobilityTrend>,
    pub sleep_vitals_latest: Option<SleepVitals>,
    pub coverage: Coverage,
    pub correlations: Vec<Correlation>,
    pub longevity: LongevityReport,
    pub race: RacePredictor,
    pub hearing: Vec<HearingDose>,
    pub body_comp: Vec<BodyCompTrend>,
    pub cycle: CycleAnalysis,
    pub insights: Vec<Insight>,
    pub goals_status: Vec<GoalStatus>,
    pub adherence: Vec<Adherence>,
    pub lab_trends: Vec<LabTrend>,
    pub disclaimer: String,
}

#[allow(clippy::too_many_arguments)]
pub fn build_insights(
    samples: &[HealthSample],
    sleeps: &[SleepSession],
    workouts: &[HealthWorkout],
    characteristics: Option<&HealthCharacteristics>,
    assessments: &[MentalAssessment],
    medications: &[Medication],
    doses: &[MedicationDose],
    labs: &[LabResult],
    goals: &[HealthGoal],
    as_of: Option<&str>,
) -> InsightsReport {
    let as_of_day = as_of
        .and_then(daynum)
        .or_else(|| latest_data_day(samples, sleeps))
        .unwrap_or(0);
    let date = as_of.map_or_else(
        || day_number_to_date(as_of_day),
        std::string::ToString::to_string,
    );
    let scores = sleep_scores(sleeps);
    let latest_score = scores.iter().rfind(|s| !s.is_nap).cloned();
    let last30: Vec<SleepScore> = scores
        .iter()
        .rev()
        .take(30)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let latest_sleep = sleeps
        .iter()
        .filter(|s| !s.is_nap)
        .max_by(|a, b| a.end_at.cmp(&b.end_at));
    InsightsReport {
        date: date.clone(),
        sleep_score_latest: latest_score,
        sleep_scores: last30,
        sleep_consistency: sleep_consistency(sleeps),
        baselines: personal_baselines(samples, as_of_day),
        readiness: readiness(samples, sleeps, workouts, &date),
        training_load: training_load_with_context(workouts, as_of_day,
            resting_hr_baseline(samples, as_of_day),
            characteristics.and_then(|c| c.date_of_birth.as_deref()).and_then(|dob| age_at(dob, as_of_day)).map(|age| 208.0 - 0.7 * age),
            matches!(characteristics.and_then(|c| c.biological_sex.as_deref()), Some("female"))),
        bp_protocol: bp_protocol(samples),
        glucose: glucose_tir(samples),
        mobility: mobility_trends(samples),
        sleep_vitals_latest: latest_sleep.map(|s| sleep_vitals(samples, s)),
        coverage: coverage_score(samples, sleeps, as_of_day),
        correlations: correlations(samples, sleeps),
        longevity: longevity(samples, sleeps, characteristics, assessments, labs, as_of_day),
        race: race_predictor_from_workouts(workouts).unwrap_or_else(|| race_predictor(samples)),
        hearing: hearing_dose(samples),
        body_comp: body_comp_trends(samples),
        cycle: cycle_analysis(samples),
        insights: rule_insights(samples, sleeps, workouts, as_of_day),
        goals_status: evaluate_goals(goals, samples),
        adherence: adherence(medications, doses, as_of_day, 30),
        lab_trends: lab_trends(labs),
        disclaimer: "wellness estimates from your stored records only, with transparent formulas and contributors; not medical advice or diagnosis".into(),
    }
}

/// Re-exported so callers can validate raw incoming samples for goals etc.
pub fn validate_health_sample(s: HealthSample) -> Result<HealthSample, HealthError> {
    validate_sample(s)
}
