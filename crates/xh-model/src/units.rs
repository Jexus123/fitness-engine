//! Typed SI units (FND-03). Inside the engine mass is kg, distance m,
//! durations s, speed m/s, energy kcal, power W, temperature degC,
//! glucose mmol/L and HR bpm. Display-unit conversions live here and are
//! pure functions with fixed constants:
//! lb = kg * `2.204_622_6`, mi = m / `1_609.344`,
//! mg/dL = mmol/L * 18.016, degF = degC * 9/5 + 32.

use serde::{Deserialize, Serialize};

macro_rules! unit_newtype {
    ($name:ident, $inner:ty, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
        pub struct $name(pub $inner);
        impl $name {
            /// The wrapped SI value.
            pub fn get(self) -> $inner {
                self.0
            }
        }
        impl From<$inner> for $name {
            fn from(v: $inner) -> Self {
                $name(v)
            }
        }
    };
}

unit_newtype!(Kg, f64, "Mass in kilograms.");
unit_newtype!(Meters, f64, "Distance in metres.");
unit_newtype!(Seconds, f64, "Duration in seconds.");
unit_newtype!(Bpm, f64, "Rate in beats per minute.");
unit_newtype!(Watts, f64, "Power in watts.");
unit_newtype!(
    Kcal,
    f64,
    "Energy in kilocalories (UX-parity exception, stored f64)."
);
unit_newtype!(MmolL, f64, "Glucose concentration in mmol/L.");
unit_newtype!(Celsius, f64, "Temperature in degrees Celsius.");
unit_newtype!(MetersPerSecond, f64, "Speed in metres per second.");
unit_newtype!(Millis, u32, "Interval in milliseconds (e.g. RR intervals).");

/// Kilograms to pounds: lb = kg * `2.204_622_6`.
pub fn kg_to_lb(kg: f64) -> f64 {
    kg * 2.204_622_6
}

/// Pounds to kilograms (inverse of [`kg_to_lb`]).
pub fn lb_to_kg(lb: f64) -> f64 {
    lb / 2.204_622_6
}

/// Metres to miles: mi = m / `1_609.344`.
pub fn meters_to_miles(m: f64) -> f64 {
    m / 1_609.344
}

/// Miles to metres (inverse of [`meters_to_miles`]).
pub fn miles_to_meters(mi: f64) -> f64 {
    mi * 1_609.344
}

/// Glucose mmol/L to mg/dL: mg/dL = mmol/L * 18.016.
pub fn mmol_l_to_mg_dl(v: f64) -> f64 {
    v * 18.016
}

/// Glucose mg/dL to mmol/L (divide by 18.016, per the brief).
pub fn mg_dl_to_mmol_l(v: f64) -> f64 {
    v / 18.016
}

/// Celsius to Fahrenheit: degF = degC * 9/5 + 32.
pub fn celsius_to_fahrenheit(c: f64) -> f64 {
    c * 9.0 / 5.0 + 32.0
}

/// Fahrenheit to Celsius (inverse of [`celsius_to_fahrenheit`]).
pub fn fahrenheit_to_celsius(f: f64) -> f64 {
    (f - 32.0) * 5.0 / 9.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_constants_match_brief() {
        assert!((kg_to_lb(1.0) - 2.204_622_6).abs() < 1e-12);
        assert!((meters_to_miles(1_609.344) - 1.0).abs() < 1e-12);
        assert!((mmol_l_to_mg_dl(1.0) - 18.016).abs() < 1e-12);
        assert!((celsius_to_fahrenheit(100.0) - 212.0).abs() < 1e-12);
    }

    #[test]
    fn round_trips() {
        for v in [0.0, 1.0, 70.5, 12_345.678, -40.0] {
            let rel = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(1.0);
            assert!(rel(lb_to_kg(kg_to_lb(v)), v), "kg round trip {v}");
            assert!(rel(miles_to_meters(meters_to_miles(v)), v));
            assert!(rel(mg_dl_to_mmol_l(mmol_l_to_mg_dl(v)), v));
            assert!(rel(fahrenheit_to_celsius(celsius_to_fahrenheit(v)), v));
        }
        assert_eq!(Kg(70.0).get(), 70.0);
        assert_eq!(Millis(812u32).get(), 812u32);
    }
}

#[cfg(test)]
mod prop_tests {
    //! FND-03: every display conversion round-trips within 1e-9
    //! relative error over 10,000 generated cases.
    use super::*;
    use proptest::prelude::*;

    fn rel_close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * a.abs().max(1.0)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(10_000))]

        #[test]
        fn kg_lb_round_trip(v in -1_000_000.0f64..1_000_000.0) {
            prop_assert!(rel_close(lb_to_kg(kg_to_lb(v)), v));
        }

        #[test]
        fn m_mi_round_trip(v in -1_000_000.0f64..1_000_000.0) {
            prop_assert!(rel_close(miles_to_meters(meters_to_miles(v)), v));
        }

        #[test]
        fn mmol_mgdl_round_trip(v in -1_000.0f64..1_000.0) {
            prop_assert!(rel_close(mg_dl_to_mmol_l(mmol_l_to_mg_dl(v)), v));
        }

        #[test]
        fn c_f_round_trip(v in -500.0f64..500.0) {
            prop_assert!(rel_close(fahrenheit_to_celsius(celsius_to_fahrenheit(v)), v));
        }
    }
}
