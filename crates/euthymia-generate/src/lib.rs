//! Offline SFT campaign planning, deterministic procedural generation, and
//! fail-closed teacher artifact ingestion. This crate performs no network
//! access and never initiates live teacher generation.

pub mod campaign;
pub mod config;
pub mod hyperagent_task;
pub mod hyperagent_web;
pub mod plan;
pub mod procedural;
pub mod rights;
pub mod taxonomy;
pub mod text;
pub mod time;

use sha2::{Digest, Sha256};

pub use config::{
    BudgetConfig, CampaignConfig, GENERATION_CONFIG_SCHEMA, GenerationConfig, GenerationLimits,
    MAX_INPUT_BYTES, PauseThresholds, TaxonomyConfig, TeacherConfig, TemplateSetConfig,
};
pub use time::{civil_from_days, utc_now_timestamp, valid_calendar_date, valid_timestamp};

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn lowercase_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::{civil_from_days, utc_now_timestamp, valid_timestamp};

    #[test]
    fn utc_timestamp_is_valid_and_epoch_conversion_is_correct() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_795), (2026, 12, 8));
        assert!(valid_timestamp(&utc_now_timestamp()));
        assert!(!valid_timestamp("2026-12-07T00:00:00é00000"));
    }
}
