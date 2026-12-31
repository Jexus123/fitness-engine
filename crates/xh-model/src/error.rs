//! Typed engine errors (FND-04). Core crates return
//! `Result<T, HealthError>`; the server maps variants to HTTP status
//! codes (Invalid/OutOfRange 422, NotFound 404, Conflict 409,
//! Unsupported 501, Parse 400).

use std::fmt;

/// Typed error for all engine crates. No `unwrap`/`expect` in lib code
/// (G-12); fallible operations return this enum instead of panicking.
#[derive(Debug, Clone, PartialEq)]
pub enum HealthError {
    /// A field failed validation.
    Invalid {
        /// Name of the offending field.
        field: &'static str,
        /// Why it is invalid.
        reason: String,
    },
    /// A numeric field fell outside its allowed range.
    OutOfRange {
        /// Name of the offending field.
        field: &'static str,
        /// Inclusive minimum.
        min: f64,
        /// Inclusive maximum.
        max: f64,
        /// The value actually supplied.
        got: f64,
    },
    /// The referenced record does not exist.
    NotFound(String),
    /// The operation conflicts with existing state (e.g. duplicate id).
    Conflict(String),
    /// The operation is recognized but not supported (yet).
    Unsupported(String),
    /// Input could not be parsed.
    Parse {
        /// Name of the expected format.
        format: &'static str,
        /// Byte offset at which parsing failed.
        at: u64,
        /// Parser message.
        msg: String,
    },
    /// An I/O failure in a crate allowed to do I/O.
    Io(String),
}

impl fmt::Display for HealthError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            HealthError::Invalid { field, reason } => {
                write!(f, "invalid {}: {}", field, reason)
            }
            HealthError::OutOfRange {
                field,
                min,
                max,
                got,
            } => write!(
                f,
                "{} {} outside allowed range {}..={}",
                field, got, min, max
            ),
            HealthError::NotFound(what) => write!(f, "not found: {}", what),
            HealthError::Conflict(what) => write!(f, "conflict: {}", what),
            HealthError::Unsupported(what) => write!(f, "unsupported: {}", what),
            HealthError::Parse { format, at, msg } => {
                write!(f, "cannot parse {} at byte {}: {}", format, at, msg)
            }
            HealthError::Io(what) => write!(f, "io error: {}", what),
        }
    }
}

impl std::error::Error for HealthError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_covers_every_variant() {
        assert!(HealthError::Invalid {
            field: "weight_kg",
            reason: "negative".into()
        }
        .to_string()
        .contains("weight_kg"));
        assert!(HealthError::OutOfRange {
            field: "reps",
            min: 1.0,
            max: 12.0,
            got: 40.0
        }
        .to_string()
        .contains("40"));
        assert_eq!(
            HealthError::NotFound("x".into()).to_string(),
            "not found: x"
        );
        assert_eq!(HealthError::Conflict("x".into()).to_string(), "conflict: x");
        assert_eq!(
            HealthError::Unsupported("x".into()).to_string(),
            "unsupported: x"
        );
        assert!(HealthError::Parse {
            format: "rfc3339",
            at: 3,
            msg: "bad".into()
        }
        .to_string()
        .contains("rfc3339"));
        assert_eq!(HealthError::Io("x".into()).to_string(), "io error: x");
    }
}
