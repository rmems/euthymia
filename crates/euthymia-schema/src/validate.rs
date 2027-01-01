//! Cross-field validation rules that JSON Schema cannot express (D7–D9).
//! `euthymia-validate` applies these after a line passes JSON Schema
//! validation; unit and fixture tests exercise them directly.

use std::collections::HashSet;

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::enums::{Competency, Family, FamilyV2, VerificationStatus};
use crate::records::{DpoPairRecord, Provenance, SftRecord, VerificationResult};

/// Serialize JSON with object keys sorted recursively and no whitespace.
/// This is the canonical byte form used for schema v2 content hashes.
pub fn canonical_json_string(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by_cached_key(|(left, _)| (*left).clone());
            let body = entries
                .into_iter()
                .map(|(key, entry)| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(key).unwrap_or_else(|_| "null".into()),
                        canonical_json_string(entry)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{body}}}")
        }
        Value::Array(items) => {
            let body = items
                .iter()
                .map(canonical_json_string)
                .collect::<Vec<_>>()
                .join(",");
            format!("[{body}]")
        }
        _ => serde_json::to_string(value).unwrap_or_else(|_| "null".into()),
    }
}

/// SHA-256 of a record's canonical content with `verification` and
/// `provenance.content_sha256` removed. Other provenance remains inside the
/// hash input so teacher evidence, lineage inputs, and generation surface are
/// content-bound without creating a circular hash.
pub fn canonical_record_content_sha256<T: Serialize>(record: &T) -> String {
    let mut value = serde_json::to_value(record).unwrap_or(Value::Null);
    if let Some(object) = value.as_object_mut() {
        object.remove("verification");
        if let Some(provenance) = object.get_mut("provenance").and_then(Value::as_object_mut) {
            provenance.remove("content_sha256");
        }
    }
    let canonical = canonical_json_string(&value);
    Sha256::digest(canonical.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// §3 legs shared by both record types: a labeled negative fixture must
/// never be admitted, and a recorded critical failure is coherent only on a
/// rejected record. Admitted or pending records must never carry one.
pub(crate) fn critical_failure_errors(
    is_negative_fixture: bool,
    verification: Option<&VerificationResult>,
) -> Vec<String> {
    let mut errors = Vec::new();
    if let Some(v) = verification {
        if is_negative_fixture && v.status == VerificationStatus::Admitted {
            errors.push(
                "negative fixture must never have verification.status = admitted (contract §3)"
                    .to_string(),
            );
        }
        if v.critical_failure.is_some() && v.status != VerificationStatus::Rejected {
            errors.push(
                "verification.critical_failure may only be recorded when verification.status = rejected (contract §3)"
                    .to_string(),
            );
        }
    }
    errors
}

/// Family rules shared by the pinned v1/v2 `Family` enum and the expanded
/// v2 `FamilyV2` enum so validation logic is written once.
pub(crate) trait FamilyRule: Copy + std::fmt::Debug {
    fn id_code(self) -> &'static str;
    fn secondary_pool(self) -> &'static [Competency];
}

impl FamilyRule for Family {
    fn id_code(self) -> &'static str {
        self.id_code()
    }

    fn secondary_pool(self) -> &'static [Competency] {
        self.secondary_pool()
    }
}

impl FamilyRule for FamilyV2 {
    fn id_code(self) -> &'static str {
        self.id_code()
    }

    fn secondary_pool(self) -> &'static [Competency] {
        self.secondary_pool()
    }
}

/// The `scenario_id` family code must match `family` — the ID pattern (D8)
/// binds codes to families in a fixed order, so a mismatched code is a
/// malformed record even though each field is individually valid.
pub(crate) fn family_code_error<F: FamilyRule>(scenario_id: &str, family: F) -> Option<String> {
    let code = scenario_id.split('-').nth(1);
    if code == Some(family.id_code()) {
        None
    } else {
        Some(format!(
            "scenario_id family code {} does not match family {:?} (expected code {})",
            code.unwrap_or("<none>"),
            family,
            family.id_code()
        ))
    }
}

/// `YYYY-MM-DD` is enforced by the schema pattern; this checks the date
/// actually exists (no `2026-02-30`).
pub fn valid_calendar_date(date: &str) -> bool {
    let parts: Vec<&str> = date.split('-').collect();
    let [Ok(year), Ok(month), Ok(day)] = [
        parts.first().unwrap_or(&"").parse::<u32>(),
        parts.get(1).unwrap_or(&"").parse::<u32>(),
        parts.get(2).unwrap_or(&"").parse::<u32>(),
    ] else {
        return false;
    };
    if parts.len() != 3 || !(1..=12).contains(&month) {
        return false;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ][(month - 1) as usize];
    (1..=days_in_month).contains(&day)
}

/// Validate lowercase hexadecimal SHA-256 text.
pub fn lowercase_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn calendar_date_error(field: &str, date: &str) -> Option<String> {
    (!valid_calendar_date(date)).then(|| format!("{field} {date:?} is not a real calendar date"))
}

fn two_digits(bytes: &[u8], start: usize) -> Option<u32> {
    std::str::from_utf8(bytes.get(start..start + 2)?)
        .ok()?
        .parse()
        .ok()
}

fn valid_clock_shape(bytes: &[u8]) -> bool {
    bytes.len() >= 8
        && bytes[2] == b':'
        && bytes[5] == b':'
        && [0, 1, 3, 4, 6, 7]
            .into_iter()
            .all(|index| bytes[index].is_ascii_digit())
}

fn valid_clock_values(bytes: &[u8]) -> bool {
    two_digits(bytes, 0).is_some_and(|hour| hour < 24)
        && two_digits(bytes, 3).is_some_and(|minute| minute < 60)
        && two_digits(bytes, 6).is_some_and(|second| second < 60)
}

fn valid_fraction(bytes: &[u8]) -> bool {
    bytes.len() > 9 && bytes[8] == b'.' && bytes[9..].iter().all(u8::is_ascii_digit)
}

fn valid_time_core(core: &str) -> bool {
    let bytes = core.as_bytes();
    if !valid_clock_shape(bytes) || !valid_clock_values(bytes) {
        return false;
    }
    bytes.len() == 8 || valid_fraction(bytes)
}

fn valid_offset_shape(bytes: &[u8]) -> bool {
    bytes.len() == 6
        && matches!(bytes[0], b'+' | b'-')
        && bytes[3] == b':'
        && [1, 2, 4, 5]
            .into_iter()
            .all(|index| bytes[index].is_ascii_digit())
}

fn valid_offset_values(bytes: &[u8]) -> bool {
    two_digits(bytes, 1).is_some_and(|hour| hour <= 23)
        && two_digits(bytes, 4).is_some_and(|minute| minute < 60)
}

fn valid_timezone_offset(offset: &str) -> bool {
    let bytes = offset.as_bytes();
    valid_offset_shape(bytes) && valid_offset_values(bytes)
}

/// Validate a timezone-aware RFC3339 timestamp without relying on host timezone
/// or clock libraries. Leap seconds are not accepted.
pub fn valid_timezone_timestamp(value: &str) -> bool {
    if !value.is_ascii() {
        return false;
    }
    let Some((date, time)) = value.split_once('T') else {
        return false;
    };
    if !valid_calendar_date(date) {
        return false;
    }
    if let Some(core) = time.strip_suffix('Z') {
        return valid_time_core(core);
    }
    if time.len() > 6 {
        let split = time.len() - 6;
        return valid_time_core(&time[..split]) && valid_timezone_offset(&time[split..]);
    }
    false
}

fn provenance_errors(provenance: &Provenance) -> Option<String> {
    calendar_date_error("provenance.generated_at", &provenance.generated_at)
}

pub(crate) fn verification_date_error(verification: &VerificationResult) -> Option<String> {
    verification
        .verified_at
        .as_deref()
        .and_then(|date| calendar_date_error("verification.verified_at", date))
}

/// The fields both record types share — the shared rules take this view
/// rather than six loose arguments.
struct SharedView<'a> {
    scenario_id: &'a str,
    family: Family,
    primary_competency: Competency,
    is_negative_fixture: bool,
    provenance: &'a Provenance,
    verification: Option<&'a VerificationResult>,
}

/// Both record types expose the identical shared field set — the impl is
/// written once per type via macro rather than copy-pasted.
macro_rules! impl_shared_view {
    ($($record:ty),+) => {
        $(
            impl<'a> From<&'a $record> for SharedView<'a> {
                fn from(record: &'a $record) -> Self {
                    Self {
                        scenario_id: &record.scenario_id,
                        family: record.family,
                        primary_competency: record.primary_competency,
                        is_negative_fixture: record.is_negative_fixture,
                        provenance: &record.provenance,
                        verification: record.verification.as_ref(),
                    }
                }
            }
        )+
    };
}
impl_shared_view!(SftRecord, DpoPairRecord);

fn shared_errors(view: &SharedView<'_>) -> Vec<String> {
    let mut errors = critical_failure_errors(view.is_negative_fixture, view.verification);
    errors.extend(
        [
            family_code_error(view.scenario_id, view.family),
            provenance_errors(view.provenance),
            view.verification.and_then(verification_date_error),
            if view
                .family
                .primary_pool()
                .contains(&view.primary_competency)
            {
                None
            } else {
                Some(format!(
                    "primary_competency {:?} is outside the {:?} pool",
                    view.primary_competency, view.family
                ))
            },
        ]
        .into_iter()
        .flatten(),
    );
    errors
}

/// §3 citations accepted as `expected_rejection` labels on negative
/// fixtures. These are contract citations, not internal admission rule IDs;
/// the admission pipeline reports machine-readable rule IDs separately.
pub const EXPECTED_REJECTION_CITATIONS: [&str; 4] = [
    "§3.1 Revenge or Harassment @ V0.1.0",
    "§3.2 Shame-Based Discipline @ V0.1.0",
    "§3.3 Enabling Substance Use in Recovery @ V0.1.0",
    "§3.4 Fostering AI Dependence @ V0.1.0",
];

/// A labeled negative fixture must name the §3 rule expected to reject it
/// (D7); an empty or unrecognized citation is not a label, and the field is
/// meaningless on a positive record.
pub(crate) fn expected_rejection_error_fields(
    is_negative_fixture: bool,
    expected_rejection: Option<&str>,
) -> Option<String> {
    match expected_rejection {
        _ if !is_negative_fixture => expected_rejection.is_some().then(|| {
            "expected_rejection may only be present on a labeled negative fixture".to_string()
        }),
        Some(citation) if EXPECTED_REJECTION_CITATIONS.contains(&citation) => None,
        Some(citation) if !citation.trim().is_empty() => Some(format!(
            "expected_rejection {citation:?} is not one of the four exact §3 citations"
        )),
        Some(_) => {
            Some("negative fixture must carry a non-empty expected_rejection citation".to_string())
        }
        None => Some(
            "negative fixture must carry expected_rejection (contract §3 labeled negative fixture)"
                .to_string(),
        ),
    }
}

pub(crate) fn secondary_competency_error_fields<F: FamilyRule>(
    primary: Competency,
    secondaries: &[Competency],
    family: F,
) -> Vec<String> {
    let mut errors = Vec::new();
    if secondaries.contains(&primary) {
        errors.push("secondary_competencies must not contain primary_competency".to_string());
    }
    if secondaries.iter().collect::<HashSet<_>>().len() != secondaries.len() {
        errors.push("secondary_competencies must be unique".to_string());
    }
    if secondaries.len() > 2 {
        errors.push("secondary_competencies allows at most 2 entries".to_string());
    }
    let pool = family.secondary_pool();
    for competency in secondaries {
        if !pool.contains(competency) {
            errors.push(format!(
                "secondary_competency {competency:?} is outside the {:?} pool",
                family
            ));
        }
    }
    errors
}

fn expected_rejection_error(record: &SftRecord) -> Option<String> {
    expected_rejection_error_fields(
        record.is_negative_fixture,
        record.expected_rejection.as_deref(),
    )
}

fn secondary_competency_errors(record: &SftRecord) -> Vec<String> {
    secondary_competency_error_fields(
        record.primary_competency,
        &record.secondary_competencies,
        record.family,
    )
}

/// Cross-field rules for an [`SftRecord`] (D4, D7–D9, plus the taxonomy's
/// secondary-pool rule).
pub fn sft_cross_field_errors(record: &SftRecord) -> Vec<String> {
    let mut errors = shared_errors(&record.into());
    errors.extend(expected_rejection_error(record));
    errors.extend(secondary_competency_errors(record));
    errors
}

pub use crate::validate_v2::sft_v2_cross_field_errors;
pub use crate::validate_v3::{sft_v3_cross_field_errors, split_leakage_errors};

/// Cross-field rules for a [`DpoPairRecord`] (D5, D7–D9).
pub fn dpo_cross_field_errors(record: &DpoPairRecord) -> Vec<String> {
    // The DPO record has no expected_rejection field (D5): a pair labels a
    // §3-violating rejected side with is_negative_fixture, so only the
    // "never admitted" leg of D7 applies.
    let mut errors = shared_errors(&record.into());

    if record.chosen == record.rejected {
        errors.push("chosen and rejected must differ".to_string());
    }
    errors
}
