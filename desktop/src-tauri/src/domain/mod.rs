//! Domain layer — pure models, expansion logic, and errors.

pub mod citation;
pub mod error;
pub mod expand;
pub mod models;

pub use error::{ApiError, DomainError, DomainResult};
pub(crate) use expand::preview_text;
pub use expand::{case_adapt, evaluate_macro, truncate};

/// Canonical UTC timestamp (RFC 3339) for record creation/updates. Fixed microsecond
/// precision with a `Z` suffix, so stamps written by this build also order correctly
/// as text. (Older rows carry variable precision and `+00:00`; compare with
/// [`ts_newer`], never as strings.)
pub(crate) fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

/// Is timestamp `a` strictly newer than `b`? Parses both as RFC 3339. Plain string
/// comparison was wrong across formats: `…:00.5+00:00` vs `…:00.000Z`, or a stamp
/// with no fraction vs one with. Unparseable stamps fall back to text order so a
/// malformed row can't panic the merge.
pub(crate) fn ts_newer(a: &str, b: &str) -> bool {
    match (
        chrono::DateTime::parse_from_rfc3339(a),
        chrono::DateTime::parse_from_rfc3339(b),
    ) {
        (Ok(x), Ok(y)) => x > y,
        _ => a > b,
    }
}

#[cfg(test)]
mod ts_tests {
    use super::*;

    #[test]
    fn ts_newer_compares_instants_not_text() {
        // Text order says "…00Z" > "…00.500+00:00" ('Z' > '.'), but .500 is later.
        assert!(ts_newer("2026-01-01T00:00:00.500+00:00", "2026-01-01T00:00:00Z"));
        assert!(!ts_newer("2026-01-01T00:00:00Z", "2026-01-01T00:00:00.500+00:00"));
        // Same instant in two spellings is a tie, not newer.
        assert!(!ts_newer("2026-01-01T00:00:00.000Z", "2026-01-01T00:00:00+00:00"));
        // Variable fraction length.
        assert!(ts_newer("2026-01-01T00:00:00.5Z", "2026-01-01T00:00:00.123456Z"));
    }

    #[test]
    fn now_iso_is_fixed_width_utc() {
        let t = now_iso();
        assert!(t.ends_with('Z') && t.len() == "2026-01-01T00:00:00.000000Z".len(), "{t}");
    }
}
