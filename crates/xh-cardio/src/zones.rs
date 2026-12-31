//! Heart-rate zones (v0.10 item 10). `HRmax` defaults to Tanaka
//! (208 - 0.7*age, Tanaka et al. 2001), with the HUNT/Nes option
//! (211 - 0.64*age, Nes et al. 2013); 220-age is never used. Zones are
//! five bands on heart-rate reserve (Karvonen: `HRrest` + % x
//! (`HRmax` - `HRrest`)). A user override of `HRmax` always wins.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HrMaxFormula {
    Tanaka,
    Hunt,
}

impl HrMaxFormula {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "tanaka" => Some(Self::Tanaka),
            "hunt" | "nes" => Some(Self::Hunt),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Tanaka => "tanaka",
            Self::Hunt => "hunt",
        }
    }
}

/// Estimated `HRmax` for an age under a formula (never 220-age).
pub fn hr_max_estimate(age_years: f64, formula: HrMaxFormula) -> f64 {
    let v = match formula {
        HrMaxFormula::Tanaka => 208.0 - 0.7 * age_years,
        HrMaxFormula::Hunt => 211.0 - 0.64 * age_years,
    };
    v.round()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeartRateZone {
    pub zone: u8,
    pub name: String,
    pub low_pct_hrr: f64,
    pub high_pct_hrr: f64,
    pub low_bpm: f64,
    pub high_bpm: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeartZones {
    pub hr_max: f64,
    pub hr_max_formula: String,
    pub hr_max_overridden: bool,
    pub resting_hr: Option<f64>,
    pub zones: Vec<HeartRateZone>,
    pub note: String,
}

const ZONE_BANDS: [(u8, &str, f64, f64); 5] = [
    (1, "Zone 1 · Recovery", 50.0, 60.0),
    (2, "Zone 2 · Fat Burn", 60.0, 70.0),
    (3, "Zone 3 · Aerobic", 70.0, 80.0),
    (4, "Zone 4 · Threshold", 80.0, 90.0),
    (5, "Zone 5 · Peak", 90.0, 100.0),
];

/// Build the five Karvonen zones. `hr_max_override` (user-set) wins over
/// the age formula; without an age or override, `HRmax` is None via Err.
pub fn heart_rate_zones(
    age_years: Option<f64>,
    resting_hr: Option<f64>,
    formula: HrMaxFormula,
    hr_max_override: Option<f64>,
) -> Result<HeartZones, String> {
    let (hr_max, overridden) = match hr_max_override {
        Some(v) => {
            if !v.is_finite() || !(80.0..=230.0).contains(&v) {
                return Err("hr_max_override must be within 80..=230 bpm".into());
            }
            (v.round(), true)
        }
        None => match age_years {
            Some(age) if age.is_finite() && age > 0.0 => (hr_max_estimate(age, formula), false),
            _ => return Err("age_years (or hr_max_override) is required to estimate HRmax".into()),
        },
    };
    let rest = resting_hr.filter(|r| r.is_finite() && *r > 0.0 && *r < hr_max);
    let reserve = hr_max - rest.unwrap_or(0.0);
    let zones = ZONE_BANDS
        .iter()
        .map(|(zone, name, lo, hi)| HeartRateZone {
            zone: *zone,
            name: name.to_string(),
            low_pct_hrr: *lo,
            high_pct_hrr: *hi,
            low_bpm: (rest.unwrap_or(0.0) + lo / 100.0 * reserve).round(),
            high_bpm: (rest.unwrap_or(0.0) + hi / 100.0 * reserve).round(),
        })
        .collect();
    Ok(HeartZones {
        hr_max,
        hr_max_formula: if overridden { "user_override".into() } else { formula.as_str().into() },
        hr_max_overridden: overridden,
        resting_hr: rest,
        zones,
        note: "Karvonen zones on heart-rate reserve; HRmax estimated (Tanaka default, HUNT optional), never 220-age; a user HRmax override wins. Estimates only.".into(),
    })
}

/// Zone number (1-5) for a heart rate under computed zones; below Zone 1
/// returns 0, at/above the top band returns 5.
pub fn zone_for_hr(hr: f64, zones: &HeartZones) -> u8 {
    let mut z = 0u8;
    for zone in &zones.zones {
        if hr >= zone.low_bpm {
            z = zone.zone;
        }
    }
    z
}

/// Minutes spent in each zone from (heart-rate, minutes) sample pairs,
/// e.g. derived from stored HR samples around a workout.
pub fn time_in_zones(samples: &[(f64, f64)], zones: &HeartZones) -> Vec<(u8, f64)> {
    let mut mins = [0.0f64; 6];
    for (hr, m) in samples {
        if hr.is_finite() && m.is_finite() && *m > 0.0 {
            mins[zone_for_hr(*hr, zones) as usize] += *m;
        }
    }
    (1..=5u8).map(|z| (z, round2(mins[z as usize]))).collect()
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hr_max_formulas_never_220_minus_age() {
        // Age 40: Tanaka 208-28=180, HUNT 211-25.6=185 (rounded).
        assert_eq!(hr_max_estimate(40.0, HrMaxFormula::Tanaka), 180.0);
        assert_eq!(hr_max_estimate(40.0, HrMaxFormula::Hunt), 185.0);
        // Never 220-age: at 20, Tanaka gives 194, not 200.
        assert_eq!(hr_max_estimate(20.0, HrMaxFormula::Tanaka), 194.0);
    }

    #[test]
    fn karvonen_zones_and_override() {
        // rest 60, max 180 -> reserve 120; Zone 2 = 60%..70% -> 132..144.
        let z = heart_rate_zones(Some(40.0), Some(60.0), HrMaxFormula::Tanaka, None).unwrap();
        assert_eq!(z.hr_max, 180.0);
        let z2 = z.zones.iter().find(|x| x.zone == 2).unwrap();
        assert_eq!((z2.low_bpm, z2.high_bpm), (132.0, 144.0));
        assert_eq!(zone_for_hr(140.0, &z), 2);
        assert_eq!(
            time_in_zones(&[(140.0, 10.0), (125.0, 5.0)], &z),
            vec![(1, 5.0), (2, 10.0), (3, 0.0), (4, 0.0), (5, 0.0)]
        );
        // User override wins over the formula.
        let o =
            heart_rate_zones(Some(40.0), Some(60.0), HrMaxFormula::Tanaka, Some(200.0)).unwrap();
        assert_eq!(o.hr_max, 200.0);
        assert!(o.hr_max_overridden);
        assert!(heart_rate_zones(None, Some(60.0), HrMaxFormula::Tanaka, None).is_err());
    }
}

#[cfg(test)]
mod prop_tests {
    //! FND-05 property test: `zone_for_hr` is monotonic in heart rate
    //! (1,000 cases).
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1_000))]

        #[test]
        fn zone_for_hr_is_monotonic(
            age in 10.0f64..90.0,
            rest in 30.0f64..100.0,
            hr1 in 0.0f64..220.0,
            dhr in 0.0f64..100.0,
        ) {
            let zones = heart_rate_zones(Some(age), Some(rest), HrMaxFormula::Tanaka, None)
                .expect("valid zones");
            let z1 = zone_for_hr(hr1, &zones);
            let z2 = zone_for_hr(hr1 + dhr, &zones);
            prop_assert!(z2 >= z1, "{} -> {} gave {} -> {}", hr1, hr1 + dhr, z1, z2);
        }
    }
}
