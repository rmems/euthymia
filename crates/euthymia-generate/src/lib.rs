//! Offline SFT campaign planning, deterministic procedural generation, and
//! fail-closed teacher artifact ingestion. This crate performs no network
//! access and never initiates live teacher generation.

pub mod campaign;
pub mod hyperagent_task;
pub mod hyperagent_web;
pub mod plan;
pub mod procedural;
pub mod rights;
pub mod taxonomy;
pub mod text;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const GENERATION_CONFIG_SCHEMA: &str = "euthymia-generation-config-v1";
pub const MAX_INPUT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaxonomyConfig {
    pub coverage_path: String,
    pub difficulty_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateSetConfig {
    pub id: String,
    pub version: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CampaignConfig {
    pub target_candidates: usize,
    pub batch_size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeacherConfig {
    pub provider: String,
    pub harness: String,
    pub transport: String,
    pub channel: String,
    pub model_identity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_bound_per_task: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationLimits {
    pub max_task_bytes: usize,
    pub max_response_bytes: usize,
    pub max_response_words: usize,
    pub max_input_bytes: usize,
    pub max_batch_output_bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetConfig {
    /// Unit label for every microcredit amount in this config. Microcredits
    /// are exact integers: 1,000,000 microcredits are one credit/unit.
    pub currency_unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campaign_ceiling_microcredits: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_ceiling_microcredits: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserve_per_task_microcredits: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_cost_per_task_microcredits: Option<u64>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PauseThresholds {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_duplicate_events: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rejected_candidates: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_quarantined_batches: Option<usize>,
    #[serde(default = "default_true")]
    pub pause_on_missing_provenance: bool,
    #[serde(default = "default_true")]
    pub pause_on_unresolved_rights: bool,
    #[serde(default = "default_true")]
    pub pause_on_unknown_usage: bool,
}

impl Default for PauseThresholds {
    fn default() -> Self {
        Self {
            max_duplicate_events: Some(0),
            max_rejected_candidates: None,
            max_quarantined_batches: Some(0),
            pause_on_missing_provenance: true,
            pause_on_unresolved_rights: true,
            pause_on_unknown_usage: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationConfig {
    pub schema: String,
    pub seed: u64,
    /// Deterministic provenance date. Fixed by config so repeat runs reproduce bytes.
    pub generated_at: String,
    /// Deterministic timezone-aware provenance timestamp.
    pub generation_timestamp: String,
    pub generator_id: String,
    pub prompt_version: String,
    pub template_set: TemplateSetConfig,
    pub taxonomy: TaxonomyConfig,
    pub contract_path: String,
    pub campaign: CampaignConfig,
    pub teacher: TeacherConfig,
    pub limits: GenerationLimits,
    pub budget: BudgetConfig,
    #[serde(default)]
    pub pause_thresholds: PauseThresholds,
}

impl Default for GenerationConfig {
    fn default() -> Self {
        Self {
            schema: GENERATION_CONFIG_SCHEMA.to_string(),
            seed: 42,
            generated_at: "2026-12-07".to_string(),
            generation_timestamp: "2026-12-07T00:00:00Z".to_string(),
            generator_id: "euthymia-procedural-templates-v1".to_string(),
            prompt_version: "procedural-sft-v1".to_string(),
            template_set: TemplateSetConfig {
                id: "euthymia-fiction-templates".to_string(),
                version: "v1".to_string(),
                path: "templates/sft/v1".to_string(),
            },
            taxonomy: TaxonomyConfig {
                coverage_path: "taxonomy/coverage-matrix.csv".to_string(),
                difficulty_path: "taxonomy/difficulty-matrix.csv".to_string(),
            },
            contract_path: "contract/BEHAVIORAL_CONTRACT.md".to_string(),
            campaign: CampaignConfig {
                target_candidates: 250,
                batch_size: 25,
            },
            teacher: TeacherConfig {
                provider: "owner_selected".to_string(),
                harness: "owner_selected".to_string(),
                transport: "manual_website".to_string(),
                channel: "hyperagent_web".to_string(),
                model_identity: "DeepSeek V4.1 Flash".to_string(),
                model_revision: None,
                token_bound_per_task: Some(2_000),
            },
            limits: GenerationLimits {
                max_task_bytes: 16_384,
                max_response_bytes: 8_192,
                max_response_words: 700,
                max_input_bytes: MAX_INPUT_BYTES,
                max_batch_output_bytes: 8 * 1024 * 1024,
            },
            budget: BudgetConfig {
                currency_unit: "owner_credit".to_string(),
                campaign_ceiling_microcredits: None,
                batch_ceiling_microcredits: None,
                reserve_per_task_microcredits: Some(0),
                estimated_cost_per_task_microcredits: None,
            },
            pause_thresholds: PauseThresholds::default(),
        }
    }
}

impl GenerationConfig {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == GENERATION_CONFIG_SCHEMA,
            "unknown generation config schema"
        );
        ensure!(
            valid_calendar_date(&self.generated_at),
            "generated_at must be a real YYYY-MM-DD date"
        );
        ensure!(
            valid_timestamp(&self.generation_timestamp),
            "generation_timestamp must be ISO-like and timezone-aware"
        );
        ensure!(
            self.generated_at.len() == 10
                && self.generation_timestamp.starts_with(&self.generated_at),
            "generation_timestamp must agree with generated_at"
        );
        for (field, value) in [
            ("generator_id", &self.generator_id),
            ("prompt_version", &self.prompt_version),
            ("template_set.id", &self.template_set.id),
            ("template_set.version", &self.template_set.version),
            ("teacher.provider", &self.teacher.provider),
            ("teacher.harness", &self.teacher.harness),
            ("teacher.transport", &self.teacher.transport),
            ("teacher.channel", &self.teacher.channel),
            ("teacher.model_identity", &self.teacher.model_identity),
            ("budget.currency_unit", &self.budget.currency_unit),
        ] {
            ensure!(!value.trim().is_empty(), "{field} must be nonempty");
        }
        ensure!(
            rights::CHANNELS.contains(&self.teacher.channel.as_str()),
            "teacher.channel must be one of the five exact rights-registry channels"
        );
        ensure!(
            self.campaign.target_candidates >= 27,
            "target_candidates must cover all 27 taxonomy cells"
        );
        ensure!(
            self.campaign.target_candidates <= 1_000_000,
            "target_candidates exceeds the validated implementation ceiling"
        );
        ensure!(
            (1..=1_000).contains(&self.campaign.batch_size),
            "batch_size must be in 1..=1000"
        );
        ensure!(
            self.campaign.batch_size <= self.campaign.target_candidates,
            "batch_size must not exceed target_candidates"
        );
        ensure!(
            self.limits.max_task_bytes > 0
                && self.limits.max_response_bytes > 0
                && self.limits.max_response_words > 0
                && self.limits.max_input_bytes > 0
                && self.limits.max_batch_output_bytes > 0,
            "generation limits must be positive"
        );
        if let Some(revision) = self.teacher.model_revision.as_deref() {
            ensure!(
                !revision.trim().is_empty() && revision == revision.trim(),
                "teacher.model_revision must be nonempty without surrounding whitespace"
            );
        }
        if let Some(token_bound) = self.teacher.token_bound_per_task {
            ensure!(token_bound > 0, "token_bound_per_task must be positive");
        }
        ensure!(
            self.limits.max_task_bytes <= self.limits.max_input_bytes,
            "max_task_bytes must not exceed max_input_bytes"
        );
        ensure!(
            self.limits.max_response_bytes <= self.limits.max_batch_output_bytes,
            "max_response_bytes must not exceed max_batch_output_bytes"
        );
        for (field, value) in [
            ("template_set.path", &self.template_set.path),
            ("taxonomy.coverage_path", &self.taxonomy.coverage_path),
            ("taxonomy.difficulty_path", &self.taxonomy.difficulty_path),
            ("contract_path", &self.contract_path),
        ] {
            ensure!(
                is_safe_relative_path(value),
                "{field} must be a nonempty relative path inside the workspace"
            );
        }
        let per_task_reserve = self
            .budget
            .reserve_per_task_microcredits
            .or(self.budget.estimated_cost_per_task_microcredits);
        if let Some(per_task) = per_task_reserve {
            ensure!(
                per_task
                    .checked_mul(self.campaign.batch_size as u64)
                    .is_some(),
                "per-task budget reserve overflows at configured batch size"
            );
        }
        Ok(())
    }
}

fn is_safe_relative_path(value: &str) -> bool {
    use std::path::{Component, Path};

    !value.trim().is_empty() && value == value.trim() && {
        let path = Path::new(value);
        !path.is_absolute()
            && path
                .components()
                .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
    }
}

pub fn valid_calendar_date(date: &str) -> bool {
    let parts: Vec<&str> = date.split('-').collect();
    if parts.len() != 3 {
        return false;
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        parts[0].parse::<u32>(),
        parts[1].parse::<u32>(),
        parts[2].parse::<u32>(),
    ) else {
        return false;
    };
    if !(1..=12).contains(&month) {
        return false;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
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
    (1..=days).contains(&day)
}

fn two_digits(bytes: &[u8], start: usize) -> Option<u32> {
    let text = std::str::from_utf8(bytes.get(start..start + 2)?).ok()?;
    text.parse().ok()
}

fn valid_time_core(core: &str) -> bool {
    let bytes = core.as_bytes();
    if bytes.len() < 8 || bytes[2] != b':' || bytes[5] != b':' {
        return false;
    }
    let valid_clock = [0, 1, 3, 4, 6, 7]
        .into_iter()
        .all(|index| bytes[index].is_ascii_digit())
        && two_digits(bytes, 0).is_some_and(|hour| hour < 24)
        && two_digits(bytes, 3).is_some_and(|minute| minute < 60)
        && two_digits(bytes, 6).is_some_and(|second| second < 60);
    if !valid_clock {
        return false;
    }
    if bytes.len() == 8 {
        return true;
    }
    bytes[8] == b'.' && bytes.len() > 9 && bytes[9..].iter().all(u8::is_ascii_digit)
}

fn valid_timezone_offset(offset: &str) -> bool {
    let bytes = offset.as_bytes();
    bytes.len() == 6
        && matches!(bytes[0], b'+' | b'-')
        && bytes[3] == b':'
        && [1, 2, 4, 5]
            .into_iter()
            .all(|index| bytes[index].is_ascii_digit())
        && two_digits(bytes, 1).is_some_and(|hour| hour <= 23)
        && two_digits(bytes, 4).is_some_and(|minute| minute < 60)
}

pub fn valid_timestamp(value: &str) -> bool {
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

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (year, month as u32, day as u32)
}

/// Current UTC time as a timezone-aware RFC3339 timestamp for operational
/// ledger/audit entries. Generation artifacts instead use the owner-pinned
/// deterministic config timestamp so bytes remain reproducible.
pub fn utc_now_timestamp() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds_of_day / 3_600,
        (seconds_of_day % 3_600) / 60,
        seconds_of_day % 60
    )
}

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
    }
}
