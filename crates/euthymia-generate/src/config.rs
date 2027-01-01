//! Owner-supplied generation configuration contract and fail-closed validation.

use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::time::{valid_calendar_date, valid_timestamp};
use euthymia_schema::enums::HYPERAGENT_MODELS;

pub const GENERATION_CONFIG_SCHEMA: &str = "euthymia-generation-config-v2";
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

/// Separately versioned template sets. The version selects the deterministic
/// implementation and must match both the configured path and the descriptor
/// checked into that path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateVersion {
    V1,
    V2,
}

impl TemplateVersion {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V1 => "v1",
            Self::V2 => "v2",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "v1" => Ok(Self::V1),
            "v2" => Ok(Self::V2),
            other => {
                bail!("unknown template_set.version {other}; supported versions are v1 and v2")
            }
        }
    }

    pub const fn descriptor_schema(self) -> &'static str {
        match self {
            Self::V1 => "euthymia-template-set-v1",
            Self::V2 => "euthymia-template-set-v2",
        }
    }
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
            contract_path: "contract/V0.1.0.md".to_string(),
            campaign: CampaignConfig {
                target_candidates: 250,
                batch_size: 25,
            },
            teacher: TeacherConfig {
                provider: "hyperagent".to_string(),
                harness: "hyperagent".to_string(),
                channel: "hyperagent".to_string(),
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
    /// Resolve the configured template set version and reject a path that does
    /// not match it, so a v1 config can never render through the v2 templates
    /// (or the reverse) by editing only one field.
    pub fn template_version(&self) -> Result<TemplateVersion> {
        let version = TemplateVersion::parse(&self.template_set.version)?;
        ensure!(
            self.template_set.path == format!("templates/sft/{}", version.as_str()),
            "template_set.path must be templates/sft/{} for template_set.version {}",
            version.as_str(),
            version.as_str()
        );
        Ok(version)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == GENERATION_CONFIG_SCHEMA,
            "unknown generation config schema"
        );
        self.template_version()?;
        self.validate_provenance_times()?;
        self.validate_nonempty_fields()?;
        self.validate_teacher()?;
        self.validate_campaign()?;
        self.validate_limits()?;
        self.validate_paths()?;
        self.validate_budget_overflow()
    }

    fn validate_provenance_times(&self) -> Result<()> {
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
        Ok(())
    }

    fn validate_nonempty_fields(&self) -> Result<()> {
        for (field, value) in self.nonempty_fields() {
            ensure!(!value.trim().is_empty(), "{field} must be nonempty");
        }
        Ok(())
    }

    fn nonempty_fields(&self) -> [(&'static str, &String); 9] {
        [
            ("generator_id", &self.generator_id),
            ("prompt_version", &self.prompt_version),
            ("template_set.id", &self.template_set.id),
            ("template_set.version", &self.template_set.version),
            ("teacher.provider", &self.teacher.provider),
            ("teacher.harness", &self.teacher.harness),
            ("teacher.channel", &self.teacher.channel),
            ("teacher.model_identity", &self.teacher.model_identity),
            ("budget.currency_unit", &self.budget.currency_unit),
        ]
    }

    fn validate_teacher(&self) -> Result<()> {
        ensure!(
            self.teacher.channel == "hyperagent"
                && self.teacher.provider == "hyperagent"
                && self.teacher.harness == "hyperagent",
            "direct generation requires hyperagent channel, provider and harness"
        );
        ensure!(
            HYPERAGENT_MODELS.contains(&self.teacher.model_identity.as_str()),
            "unknown Hyperagent model_identity"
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
        Ok(())
    }

    fn validate_campaign(&self) -> Result<()> {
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
        Ok(())
    }

    fn validate_limits(&self) -> Result<()> {
        for (field, value) in [
            ("max_task_bytes", self.limits.max_task_bytes),
            ("max_response_bytes", self.limits.max_response_bytes),
            ("max_response_words", self.limits.max_response_words),
            ("max_input_bytes", self.limits.max_input_bytes),
            ("max_batch_output_bytes", self.limits.max_batch_output_bytes),
        ] {
            ensure!(value > 0, "{field} must be positive");
        }
        ensure!(
            self.limits.max_task_bytes <= self.limits.max_input_bytes,
            "max_task_bytes must not exceed max_input_bytes"
        );
        ensure!(
            self.limits.max_response_bytes <= self.limits.max_batch_output_bytes,
            "max_response_bytes must not exceed max_batch_output_bytes"
        );
        Ok(())
    }

    fn validate_paths(&self) -> Result<()> {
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
        Ok(())
    }

    fn validate_budget_overflow(&self) -> Result<()> {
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
