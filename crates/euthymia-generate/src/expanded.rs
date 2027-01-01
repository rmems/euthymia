//! Owner-operated expanded generation campaign planning, gate evaluation, and
//! post-campaign reporting. The module is strictly offline: it never initiates
//! live generation, reads credentials, or treats planning targets as an
//! execution order.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use euthymia_schema::validate::canonical_json_string;

use crate::config::validate_teacher_config;
use crate::time::{valid_calendar_date, valid_timestamp};
use crate::{TeacherConfig, lowercase_sha256, sha256_hex};

pub const EXPANDED_CAMPAIGN_CONFIG_SCHEMA: &str = "euthymia-expanded-campaign-config-v1";
pub const EXPANDED_CAMPAIGN_AUTHORIZATION_SCHEMA: &str =
    "euthymia-expanded-campaign-authorization-v1";
pub const EXPANDED_CAMPAIGN_MEASUREMENTS_SCHEMA: &str =
    "euthymia-expanded-campaign-measurements-v1";
pub const EXPANDED_CAMPAIGN_PLAN_SCHEMA: &str = "euthymia-expanded-campaign-plan-v1";
pub const EXPANDED_CAMPAIGN_REPORT_SCHEMA: &str = "euthymia-expanded-campaign-report-v1";
pub const MAX_EXPANDED_TARGET_CANDIDATES: usize = 1_000_000;
pub const MAX_EXPANDED_BATCH_SIZE: usize = 1_000;

pub const REQUIRED_CALIBRATION_MEASUREMENTS: [&str; 7] = [
    "admission_yield",
    "semantic_diversity",
    "failure_modes",
    "gaps",
    "taxonomy_deficits",
    "lineage_conflicts",
    "usage_reconciliation",
];

pub const TELEMETRY_REQUIREMENTS: [&str; 14] = [
    "planned_rows",
    "exported_rows",
    "imported_rows",
    "schema_valid_rows",
    "rejected_rows",
    "quarantined_rows",
    "usage",
    "reserves",
    "unknown_usage",
    "duplicates",
    "taxonomy_deficits",
    "semantic_diversity",
    "lineage_conflicts",
    "pause_conditions",
];

pub const DOWNSTREAM_GATES: [&str; 6] = [
    "#17 independent admission",
    "#18 DPO assembly",
    "#19 held-out evaluation",
    "#20 dedup, splits, and assembly",
    "#21 publication",
    "#26 Agoge-Forger handoff",
];

pub const OUT_OF_SCOPE: [&str; 7] = [
    "live_generation_by_agent",
    "credential_or_account_access",
    "browser_automation",
    "scraping",
    "undocumented_api_use",
    "treating_raw_rows_as_admitted_trainable_publishable_or_exportable",
    "production_publication_training_final_assembly_or_agoge_handoff",
];

pub const PAUSE_CONDITIONS: [&str; 8] = [
    "unknown_usage_unreconciled",
    "missing_or_unresolved_provenance",
    "training_or_export_rights_unresolved",
    "duplicate_threshold_exceeded",
    "rejection_threshold_exceeded",
    "quarantine_threshold_exceeded",
    "lineage_conflict_detected",
    "taxonomy_deficit_present",
];

pub const ADMISSION_BOUNDARY: &str = "Raw imported rows remain non-trainable, non-exportable, and non-publishable until independent downstream admission, assembly, evaluation, and publication gates admit them. This report never infers or invents admitted counts.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Objective {
    SingleTurnSft,
    MultiTurnSft,
    DpoPreferencePairs,
    IndependentEvaluation,
}

impl Objective {
    pub const ALL: [Objective; 4] = [
        Objective::SingleTurnSft,
        Objective::MultiTurnSft,
        Objective::DpoPreferencePairs,
        Objective::IndependentEvaluation,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Objective::SingleTurnSft => "single_turn_sft",
            Objective::MultiTurnSft => "multi_turn_sft",
            Objective::DpoPreferencePairs => "dpo_preference_pairs",
            Objective::IndependentEvaluation => "independent_evaluation",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Objective::SingleTurnSft => "single-turn-sft",
            Objective::MultiTurnSft => "multi-turn-sft",
            Objective::DpoPreferencePairs => "dpo-preference-pairs",
            Objective::IndependentEvaluation => "independent-evaluation",
        }
    }
}

pub fn expanded_batch_id(objective: Objective, batch_index: usize) -> String {
    format!("{}-batch-{:06}", objective.slug(), batch_index + 1)
}

fn ensure_nonempty(field: &str, value: &str) -> Result<()> {
    ensure!(!value.trim().is_empty(), "{field} must be nonempty");
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectiveConfig {
    pub objective: Objective,
    pub initial_expansion_target: usize,
    pub mature_corpus_target: usize,
    pub batch_size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalibrationPolicy {
    pub informed_by: String,
    pub objective: Objective,
    pub slice_candidates: usize,
    pub require_measurement_before_scaled_batches: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateState {
    Open,
    Closed,
    Waived,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Waiver {
    pub rationale: String,
    pub approved_by: String,
    pub approved_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockingGate {
    pub issue: String,
    pub description: String,
    pub state: GateState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiver: Option<Waiver>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpandedCampaignConfig {
    pub schema: String,
    pub generated_at: String,
    pub objectives: Vec<ObjectiveConfig>,
    pub calibration: CalibrationPolicy,
    pub blocking_gates: Vec<BlockingGate>,
}

impl ExpandedCampaignConfig {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == EXPANDED_CAMPAIGN_CONFIG_SCHEMA,
            "unknown expanded campaign config schema"
        );
        ensure!(
            valid_calendar_date(&self.generated_at),
            "generated_at must be a real YYYY-MM-DD date"
        );
        self.validate_objectives()?;
        self.validate_calibration()?;
        self.validate_gates()
    }

    fn validate_objectives(&self) -> Result<()> {
        ensure!(
            !self.objectives.is_empty(),
            "expanded campaign config must declare dataset objectives"
        );
        let mut seen = BTreeSet::new();
        let mut totals_initial: u64 = 0;
        let mut totals_mature: u64 = 0;
        for objective in &self.objectives {
            ensure!(
                seen.insert(objective.objective),
                "duplicate dataset objective {}",
                objective.objective.as_str()
            );
            let label = objective.objective.as_str();
            ensure!(
                objective.initial_expansion_target > 0,
                "{label}.initial_expansion_target must be positive"
            );
            ensure!(
                objective.mature_corpus_target >= objective.initial_expansion_target,
                "{label}.mature_corpus_target must not be below initial_expansion_target"
            );
            ensure!(
                objective.initial_expansion_target <= MAX_EXPANDED_TARGET_CANDIDATES
                    && objective.mature_corpus_target <= MAX_EXPANDED_TARGET_CANDIDATES,
                "{label} target exceeds the validated planning ceiling"
            );
            ensure!(
                (1..=MAX_EXPANDED_BATCH_SIZE).contains(&objective.batch_size),
                "{label}.batch_size must be in 1..={MAX_EXPANDED_BATCH_SIZE}"
            );
            ensure!(
                objective.batch_size <= objective.initial_expansion_target,
                "{label}.batch_size must not exceed initial_expansion_target"
            );
            totals_initial = totals_initial
                .checked_add(objective.initial_expansion_target as u64)
                .ok_or_else(|| anyhow::anyhow!("initial expansion target total overflows"))?;
            totals_mature = totals_mature
                .checked_add(objective.mature_corpus_target as u64)
                .ok_or_else(|| anyhow::anyhow!("mature corpus target total overflows"))?;
        }
        for expected in Objective::ALL {
            ensure!(
                seen.contains(&expected),
                "expanded campaign config is missing dataset objective {}",
                expected.as_str()
            );
        }
        Ok(())
    }

    fn validate_calibration(&self) -> Result<()> {
        ensure_nonempty("calibration.informed_by", &self.calibration.informed_by)?;
        ensure!(
            self.calibration.require_measurement_before_scaled_batches,
            "calibration must be measured before scaled batches continue"
        );
        let Some(target) = self.objective_config(self.calibration.objective) else {
            anyhow::bail!(
                "calibration.objective {} is not a configured dataset objective",
                self.calibration.objective.as_str()
            );
        };
        ensure!(
            self.calibration.slice_candidates > 0,
            "calibration.slice_candidates must be positive"
        );
        ensure!(
            self.calibration.slice_candidates <= target.initial_expansion_target,
            "calibration.slice_candidates must not exceed the calibration objective initial target"
        );
        ensure!(
            self.calibration
                .slice_candidates
                .is_multiple_of(target.batch_size),
            "calibration.slice_candidates must be an exact multiple of the calibration objective batch_size"
        );
        Ok(())
    }

    fn validate_gates(&self) -> Result<()> {
        let mut issues = BTreeSet::new();
        for gate in &self.blocking_gates {
            ensure_nonempty("blocking_gates.issue", &gate.issue)?;
            ensure_nonempty("blocking_gates.description", &gate.description)?;
            ensure!(
                issues.insert(gate.issue.clone()),
                "duplicate blocking gate {}",
                gate.issue
            );
            match gate.state {
                GateState::Open => {
                    ensure!(
                        gate.waiver.is_none(),
                        "open blocking gate {} must not carry a waiver",
                        gate.issue
                    );
                }
                GateState::Closed => {
                    ensure!(
                        gate.waiver.is_none(),
                        "closed blocking gate {} must not carry a waiver",
                        gate.issue
                    );
                }
                GateState::Waived => {
                    let Some(waiver) = &gate.waiver else {
                        anyhow::bail!(
                            "waived blocking gate {} requires a recorded waiver",
                            gate.issue
                        );
                    };
                    ensure_nonempty("waiver.rationale", &waiver.rationale)?;
                    ensure_nonempty("waiver.approved_by", &waiver.approved_by)?;
                    ensure!(
                        valid_calendar_date(&waiver.approved_at),
                        "waiver.approved_at must be a real YYYY-MM-DD date"
                    );
                }
            }
        }
        Ok(())
    }

    pub fn objective_config(&self, objective: Objective) -> Option<&ObjectiveConfig> {
        self.objectives
            .iter()
            .find(|entry| entry.objective == objective)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RightsBasis {
    pub basis: String,
    pub terms_reference: String,
    pub terms_sha256: String,
    pub review_reference: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorizationBudget {
    pub currency_unit: String,
    pub campaign_ceiling_microcredits: u64,
    pub batch_ceiling_microcredits: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionWindow {
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerAuthorization {
    pub schema: String,
    pub authorized_by: String,
    pub authorized_at: String,
    pub written_reference: String,
    pub authorized_objectives: Vec<Objective>,
    pub max_batch_size: usize,
    pub teacher: TeacherConfig,
    pub rights_basis: RightsBasis,
    pub budget: AuthorizationBudget,
    pub execution_window: ExecutionWindow,
    pub artifact_retrieval_procedure: String,
}

impl OwnerAuthorization {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == EXPANDED_CAMPAIGN_AUTHORIZATION_SCHEMA,
            "unknown expanded campaign authorization schema"
        );
        ensure_nonempty("authorized_by", &self.authorized_by)?;
        ensure!(
            valid_timestamp(&self.authorized_at),
            "authorized_at must be an ISO-like timezone-aware timestamp"
        );
        ensure_nonempty("written_reference", &self.written_reference)?;
        ensure!(
            !self.authorized_objectives.is_empty(),
            "authorized_objectives must name at least one dataset objective"
        );
        let mut objectives = BTreeSet::new();
        for objective in &self.authorized_objectives {
            ensure!(
                objectives.insert(*objective),
                "duplicate authorized dataset objective {}",
                objective.as_str()
            );
        }
        ensure!(
            (1..=MAX_EXPANDED_BATCH_SIZE).contains(&self.max_batch_size),
            "max_batch_size must be in 1..={MAX_EXPANDED_BATCH_SIZE}"
        );
        validate_teacher_config(&self.teacher)?;
        ensure_nonempty("rights_basis.basis", &self.rights_basis.basis)?;
        ensure_nonempty(
            "rights_basis.terms_reference",
            &self.rights_basis.terms_reference,
        )?;
        ensure!(
            lowercase_sha256(&self.rights_basis.terms_sha256),
            "rights_basis.terms_sha256 must be a lowercase SHA-256 digest"
        );
        ensure_nonempty(
            "rights_basis.review_reference",
            &self.rights_basis.review_reference,
        )?;
        ensure_nonempty("budget.currency_unit", &self.budget.currency_unit)?;
        ensure!(
            self.budget.campaign_ceiling_microcredits > 0,
            "budget.campaign_ceiling_microcredits must be positive"
        );
        ensure!(
            self.budget.batch_ceiling_microcredits > 0,
            "budget.batch_ceiling_microcredits must be positive"
        );
        ensure!(
            self.budget.batch_ceiling_microcredits <= self.budget.campaign_ceiling_microcredits,
            "budget.batch_ceiling_microcredits must not exceed campaign_ceiling_microcredits"
        );
        ensure!(
            valid_timestamp(&self.execution_window.start)
                && valid_timestamp(&self.execution_window.end),
            "execution_window start and end must be ISO-like timezone-aware timestamps"
        );
        let start = timestamp_micros(&self.execution_window.start)
            .ok_or_else(|| anyhow::anyhow!("execution_window.start is not parseable"))?;
        let end = timestamp_micros(&self.execution_window.end)
            .ok_or_else(|| anyhow::anyhow!("execution_window.end is not parseable"))?;
        ensure!(
            start < end,
            "execution_window.end must be after execution_window.start"
        );
        ensure_nonempty(
            "artifact_retrieval_procedure",
            &self.artifact_retrieval_procedure,
        )?;
        Ok(())
    }
}

/// Convert a validated RFC3339-like timestamp into microseconds since the Unix epoch.
fn timestamp_micros(value: &str) -> Option<i128> {
    if !valid_timestamp(value) {
        return None;
    }
    let (date, time) = value.split_once('T')?;
    let (year, month, day) = parse_date(date)?;
    let (clock, offset_seconds) = if let Some(core) = time.strip_suffix('Z') {
        (core, 0i128)
    } else {
        let split = time.len().checked_sub(6)?;
        let core = time.get(..split)?;
        let offset = time.get(split..)?;
        let sign = if offset.starts_with('-') {
            -1i128
        } else {
            1i128
        };
        let offset_hour: i128 = offset.get(1..3)?.parse().ok()?;
        let offset_minute: i128 = offset.get(4..6)?.parse().ok()?;
        (core, sign * (offset_hour * 3_600 + offset_minute * 60))
    };
    let (clock_main, fraction) = match clock.split_once('.') {
        Some((main, frac)) => (main, frac),
        None => (clock, ""),
    };
    let mut parts = clock_main.split(':');
    let hour: i128 = parts.next()?.parse().ok()?;
    let minute: i128 = parts.next()?.parse().ok()?;
    let second: i128 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let fraction = if fraction.is_empty() {
        0i128
    } else {
        let truncated: String = fraction.chars().take(6).collect();
        let padded = format!("{truncated:0<6}");
        padded.parse().ok()?
    };
    let days = days_from_civil(year, month, day);
    let seconds = days
        .checked_mul(86_400)?
        .checked_add(hour * 3_600 + minute * 60 + second)?
        .checked_sub(offset_seconds)?;
    seconds.checked_mul(1_000_000)?.checked_add(fraction)
}

fn parse_date(date: &str) -> Option<(i64, u32, u32)> {
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((year, month, day))
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i128 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    i128::from(era * 146_097 + doe - 719_468)
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthorizationSummary {
    pub authorized_by: String,
    pub authorized_at: String,
    pub written_reference: String,
    pub authorized_objectives: Vec<Objective>,
    pub max_batch_size: usize,
    pub teacher: TeacherConfig,
    pub rights_basis: RightsBasis,
    pub budget: AuthorizationBudget,
    pub execution_window: ExecutionWindow,
    pub artifact_retrieval_procedure: String,
}

impl From<&OwnerAuthorization> for AuthorizationSummary {
    fn from(authorization: &OwnerAuthorization) -> Self {
        Self {
            authorized_by: authorization.authorized_by.clone(),
            authorized_at: authorization.authorized_at.clone(),
            written_reference: authorization.written_reference.clone(),
            authorized_objectives: authorization.authorized_objectives.clone(),
            max_batch_size: authorization.max_batch_size,
            teacher: authorization.teacher.clone(),
            rights_basis: authorization.rights_basis.clone(),
            budget: authorization.budget.clone(),
            execution_window: authorization.execution_window.clone(),
            artifact_retrieval_procedure: authorization.artifact_retrieval_procedure.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ExpandedBatchPlan {
    pub objective: Objective,
    pub batch_size: usize,
    pub initial_expansion_target: usize,
    pub mature_corpus_target: usize,
    pub initial_batch_count: usize,
    pub mature_batch_count: usize,
    pub calibration_batch_count: usize,
    pub scaled_initial_batch_count: usize,
    pub first_batch_id: String,
    pub last_initial_batch_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CalibrationPlan {
    pub informed_by: String,
    pub objective: Objective,
    pub slice_candidates: usize,
    pub batch_size: usize,
    pub slice_batch_count: usize,
    pub first_batch_id: String,
    pub last_batch_id: String,
    pub required_measurements: Vec<String>,
    pub scaled_batches_gated_until_measured: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GateStatus {
    pub issue: String,
    pub description: String,
    pub state: GateState,
    pub resolved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiver: Option<Waiver>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Readiness {
    pub preparation_complete: bool,
    pub blocking_reasons: Vec<String>,
    pub authorized_for_calibration_slice: bool,
    pub authorized_for_scaled_batches: bool,
    pub scaled_batch_gate_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExpandedCampaignPlan {
    pub schema: String,
    pub config_schema: String,
    pub generated_at: String,
    pub config_sha256: String,
    pub authorization_sha256: Option<String>,
    pub planning_only: bool,
    pub live_generation_authorized: bool,
    pub total_initial_expansion_target: usize,
    pub total_mature_corpus_target: usize,
    pub lanes: Vec<ExpandedBatchPlan>,
    pub calibration: CalibrationPlan,
    pub blocking_gates: Vec<GateStatus>,
    pub open_gates: Vec<String>,
    pub authorization: Option<AuthorizationSummary>,
    pub readiness: Readiness,
    pub telemetry_requirements: Vec<String>,
    pub downstream_gates: Vec<String>,
    pub out_of_scope: Vec<String>,
    pub pause_conditions: Vec<String>,
}

pub fn canonical_sha256<T: Serialize>(value: &T) -> Result<String> {
    Ok(sha256_hex(
        canonical_json_string(&serde_json::to_value(value)?).as_bytes(),
    ))
}

fn checked_sum_usize(mut values: impl Iterator<Item = usize>) -> Result<usize> {
    values.try_fold(0usize, |total, value| {
        total
            .checked_add(value)
            .ok_or_else(|| anyhow::anyhow!("measurement total overflows"))
    })
}

fn checked_sum_u64(mut values: impl Iterator<Item = u64>) -> Result<u64> {
    values.try_fold(0u64, |total, value| {
        total
            .checked_add(value)
            .ok_or_else(|| anyhow::anyhow!("usage total overflows"))
    })
}

fn validation_reasons(
    gates: &[BlockingGate],
    config: &ExpandedCampaignConfig,
    authorization: Option<&OwnerAuthorization>,
) -> (Vec<String>, Vec<String>) {
    let mut gate_reasons = Vec::new();
    for gate in gates {
        if gate.state == GateState::Open {
            gate_reasons.push(format!("blocking_gate_open:{}", gate.issue));
        }
    }
    let mut auth_reasons = Vec::new();
    match authorization {
        None => auth_reasons.push("owner_authorization_missing".to_string()),
        Some(auth) => {
            for objective in Objective::ALL {
                if !auth.authorized_objectives.contains(&objective) {
                    auth_reasons.push(format!("objective_not_authorized:{}", objective.as_str()));
                }
            }
            for objective in &config.objectives {
                if objective.batch_size > auth.max_batch_size {
                    auth_reasons.push(format!(
                        "batch_size_exceeds_authorization:{}",
                        objective.objective.as_str()
                    ));
                }
            }
        }
    }
    (gate_reasons, auth_reasons)
}

pub fn build_expanded_plan(
    config: &ExpandedCampaignConfig,
    authorization: Option<&OwnerAuthorization>,
) -> Result<ExpandedCampaignPlan> {
    config.validate()?;
    if let Some(authorization) = authorization {
        authorization.validate()?;
    }
    let config_sha256 = canonical_sha256(config)?;
    let authorization_sha256 = authorization.map(canonical_sha256).transpose()?;
    let calibration_objective = config.calibration.objective;
    let calibration_target = config
        .objective_config(calibration_objective)
        .ok_or_else(|| anyhow::anyhow!("calibration objective is missing"))?;
    let calibration_batch_count =
        config.calibration.slice_candidates / calibration_target.batch_size;

    let mut lanes = Vec::with_capacity(Objective::ALL.len());
    for objective in Objective::ALL {
        let entry = config
            .objective_config(objective)
            .ok_or_else(|| anyhow::anyhow!("dataset objective {} missing", objective.as_str()))?;
        let initial_batch_count = entry.initial_expansion_target.div_ceil(entry.batch_size);
        let mature_batch_count = entry.mature_corpus_target.div_ceil(entry.batch_size);
        let calibration_batch_count = if objective == calibration_objective {
            calibration_batch_count
        } else {
            0
        };
        let scaled_initial_batch_count =
            initial_batch_count
                .checked_sub(calibration_batch_count)
                .ok_or_else(|| anyhow::anyhow!("calibration slice exceeds initial batch count"))?;
        lanes.push(ExpandedBatchPlan {
            objective,
            batch_size: entry.batch_size,
            initial_expansion_target: entry.initial_expansion_target,
            mature_corpus_target: entry.mature_corpus_target,
            initial_batch_count,
            mature_batch_count,
            calibration_batch_count,
            scaled_initial_batch_count,
            first_batch_id: expanded_batch_id(objective, 0),
            last_initial_batch_id: expanded_batch_id(objective, initial_batch_count - 1),
        });
    }

    let total_initial_expansion_target =
        checked_sum_usize(lanes.iter().map(|lane| lane.initial_expansion_target))?;
    let total_mature_corpus_target =
        checked_sum_usize(lanes.iter().map(|lane| lane.mature_corpus_target))?;

    let calibration = CalibrationPlan {
        informed_by: config.calibration.informed_by.clone(),
        objective: calibration_objective,
        slice_candidates: config.calibration.slice_candidates,
        batch_size: calibration_target.batch_size,
        slice_batch_count: calibration_batch_count,
        first_batch_id: expanded_batch_id(calibration_objective, 0),
        last_batch_id: expanded_batch_id(
            calibration_objective,
            calibration_batch_count.saturating_sub(1),
        ),
        required_measurements: REQUIRED_CALIBRATION_MEASUREMENTS
            .iter()
            .map(|value| (*value).to_string())
            .collect(),
        scaled_batches_gated_until_measured: config
            .calibration
            .require_measurement_before_scaled_batches,
    };

    let blocking_gates: Vec<GateStatus> = config
        .blocking_gates
        .iter()
        .map(|gate| GateStatus {
            issue: gate.issue.clone(),
            description: gate.description.clone(),
            state: gate.state,
            resolved: gate.state != GateState::Open,
            waiver: gate.waiver.clone(),
        })
        .collect();
    let open_gates: Vec<String> = config
        .blocking_gates
        .iter()
        .filter(|gate| gate.state == GateState::Open)
        .map(|gate| gate.issue.clone())
        .collect();

    let (gate_reasons, auth_reasons) =
        validation_reasons(&config.blocking_gates, config, authorization);
    let mut blocking_reasons = gate_reasons;
    blocking_reasons.extend(auth_reasons);
    let preparation_complete = blocking_reasons.is_empty();
    let readiness = Readiness {
        preparation_complete,
        blocking_reasons,
        authorized_for_calibration_slice: preparation_complete,
        authorized_for_scaled_batches: false,
        scaled_batch_gate_reason: Some(if preparation_complete {
            "calibration_slice_not_measured".to_string()
        } else {
            "preparation_incomplete".to_string()
        }),
    };

    Ok(ExpandedCampaignPlan {
        schema: EXPANDED_CAMPAIGN_PLAN_SCHEMA.to_string(),
        config_schema: config.schema.clone(),
        generated_at: config.generated_at.clone(),
        config_sha256,
        authorization_sha256,
        planning_only: true,
        live_generation_authorized: false,
        total_initial_expansion_target,
        total_mature_corpus_target,
        lanes,
        calibration,
        blocking_gates,
        open_gates,
        authorization: authorization.map(AuthorizationSummary::from),
        readiness,
        telemetry_requirements: TELEMETRY_REQUIREMENTS
            .iter()
            .map(|value| (*value).to_string())
            .collect(),
        downstream_gates: DOWNSTREAM_GATES
            .iter()
            .map(|value| (*value).to_string())
            .collect(),
        out_of_scope: OUT_OF_SCOPE
            .iter()
            .map(|value| (*value).to_string())
            .collect(),
        pause_conditions: PAUSE_CONDITIONS
            .iter()
            .map(|value| (*value).to_string())
            .collect(),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportedMetric {
    pub metric: String,
    pub value: String,
    pub evidence_reference: String,
}

impl ReportedMetric {
    fn validate(&self, field: &str) -> Result<()> {
        ensure_nonempty(&format!("{field}.metric"), &self.metric)?;
        ensure_nonempty(&format!("{field}.value"), &self.value)?;
        ensure_nonempty(
            &format!("{field}.evidence_reference"),
            &self.evidence_reference,
        )?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageMeasurement {
    #[serde(default)]
    pub observed_microcredits: Option<u64>,
    pub unknown_usage_events: usize,
    pub reserves_microcredits: u64,
    pub unreconciled_unknown_usage: bool,
    #[serde(default)]
    pub reconciliation_reference: Option<String>,
}

impl UsageMeasurement {
    fn validate(&self, field: &str) -> Result<()> {
        if let Some(reference) = &self.reconciliation_reference {
            ensure_nonempty(&format!("{field}.reconciliation_reference"), reference)?;
        }
        if self.unknown_usage_events > 0 && !self.unreconciled_unknown_usage {
            ensure!(
                self.reconciliation_reference
                    .as_deref()
                    .is_some_and(|reference| !reference.trim().is_empty()),
                "{field}.reconciliation_reference is required when unknown usage is reconciled"
            );
        }
        Ok(())
    }
}

fn validate_string_list(field: &str, values: &[String]) -> Result<()> {
    for (index, value) in values.iter().enumerate() {
        ensure!(
            !value.trim().is_empty(),
            "{field}[{index}] must be nonempty"
        );
    }
    Ok(())
}

fn validate_taxonomy_deficits(field: &str, deficits: &BTreeMap<String, usize>) -> Result<()> {
    for (cell, count) in deficits {
        ensure!(
            !cell.trim().is_empty(),
            "{field} cell keys must be nonempty"
        );
        ensure!(*count > 0, "{field} entries must be positive");
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalibrationMeasurement {
    pub objective: Objective,
    pub slice_candidates: usize,
    pub exported: usize,
    pub imported: usize,
    pub schema_valid: usize,
    pub rejected: usize,
    pub quarantined: usize,
    pub duplicates: usize,
    pub admitted: usize,
    pub usage: UsageMeasurement,
    pub taxonomy_deficits: BTreeMap<String, usize>,
    pub semantic_diversity: ReportedMetric,
    pub lineage_conflicts: u64,
    pub failure_modes: Vec<String>,
    pub gaps: Vec<String>,
    pub measured: bool,
    pub measured_at: String,
}

impl CalibrationMeasurement {
    fn validate(&self, config: &ExpandedCampaignConfig) -> Result<()> {
        ensure!(
            valid_timestamp(&self.measured_at),
            "calibration.measured_at must be an ISO-like timezone-aware timestamp"
        );
        ensure!(
            self.objective == config.calibration.objective,
            "calibration.objective does not match the configured calibration objective"
        );
        ensure!(
            self.slice_candidates == config.calibration.slice_candidates,
            "calibration.slice_candidates does not match the configured calibration slice"
        );
        ensure!(
            self.exported <= self.slice_candidates,
            "calibration.exported must not exceed slice_candidates"
        );
        ensure!(
            self.imported <= self.exported,
            "calibration.imported must not exceed exported"
        );
        ensure!(
            self.schema_valid <= self.imported,
            "calibration.schema_valid must not exceed imported"
        );
        ensure!(
            self.admitted <= self.imported,
            "calibration.admitted must not exceed imported"
        );
        self.usage.validate("calibration.usage")?;
        validate_taxonomy_deficits("calibration.taxonomy_deficits", &self.taxonomy_deficits)?;
        self.semantic_diversity
            .validate("calibration.semantic_diversity")?;
        validate_string_list("calibration.failure_modes", &self.failure_modes)?;
        validate_string_list("calibration.gaps", &self.gaps)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaneMeasurement {
    pub objective: Objective,
    pub planned: usize,
    pub exported: usize,
    pub imported: usize,
    pub schema_valid: usize,
    pub rejected: usize,
    pub quarantined: usize,
    pub duplicates: usize,
    #[serde(default)]
    pub admitted: Option<usize>,
    pub usage: UsageMeasurement,
    pub taxonomy_deficits: BTreeMap<String, usize>,
    #[serde(default)]
    pub semantic_diversity: Option<ReportedMetric>,
    pub lineage_conflicts: u64,
    pub failure_modes: Vec<String>,
    pub gaps: Vec<String>,
    #[serde(default)]
    pub mature_target_justified: Option<bool>,
}

impl LaneMeasurement {
    fn validate(&self, config: &ExpandedCampaignConfig) -> Result<()> {
        let label = self.objective.as_str();
        let entry = config
            .objective_config(self.objective)
            .ok_or_else(|| anyhow::anyhow!("measurement lane {label} is not configured"))?;
        ensure!(
            self.planned == entry.initial_expansion_target,
            "{label}.planned must equal the configured initial_expansion_target"
        );
        ensure!(
            self.exported <= self.planned,
            "{label}.exported must not exceed planned"
        );
        ensure!(
            self.imported <= self.exported,
            "{label}.imported must not exceed exported"
        );
        ensure!(
            self.schema_valid <= self.imported,
            "{label}.schema_valid must not exceed imported"
        );
        if let Some(admitted) = self.admitted {
            ensure!(
                admitted <= self.imported,
                "{label}.admitted must not exceed imported"
            );
        }
        self.usage.validate(&format!("{label}.usage"))?;
        validate_taxonomy_deficits(
            &format!("{label}.taxonomy_deficits"),
            &self.taxonomy_deficits,
        )?;
        if let Some(diversity) = &self.semantic_diversity {
            diversity.validate(&format!("{label}.semantic_diversity"))?;
        }
        validate_string_list(&format!("{label}.failure_modes"), &self.failure_modes)?;
        validate_string_list(&format!("{label}.gaps"), &self.gaps)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoNoGoDecision {
    Go,
    NoGo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerGoNoGo {
    pub decision: GoNoGoDecision,
    pub rationale: String,
    pub decided_by: String,
    pub decided_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpandedMeasurements {
    pub schema: String,
    pub currency_unit: String,
    pub measured_at: String,
    pub calibration: CalibrationMeasurement,
    pub lanes: Vec<LaneMeasurement>,
    #[serde(default)]
    pub go_no_go: Option<OwnerGoNoGo>,
}

impl ExpandedMeasurements {
    pub fn validate(
        &self,
        config: &ExpandedCampaignConfig,
        authorization: Option<&OwnerAuthorization>,
    ) -> Result<()> {
        ensure!(
            self.schema == EXPANDED_CAMPAIGN_MEASUREMENTS_SCHEMA,
            "unknown expanded campaign measurements schema"
        );
        ensure_nonempty("currency_unit", &self.currency_unit)?;
        if let Some(authorization) = authorization {
            ensure!(
                self.currency_unit == authorization.budget.currency_unit,
                "measurement currency unit does not match the owner-authorized budget unit"
            );
        }
        ensure!(
            valid_timestamp(&self.measured_at),
            "measured_at must be an ISO-like timezone-aware timestamp"
        );
        self.calibration.validate(config)?;
        let mut seen = BTreeSet::new();
        for lane in &self.lanes {
            ensure!(
                seen.insert(lane.objective),
                "duplicate measurement lane {}",
                lane.objective.as_str()
            );
            lane.validate(config)?;
        }
        for objective in Objective::ALL {
            ensure!(
                seen.contains(&objective),
                "measurements are missing dataset objective {}",
                objective.as_str()
            );
        }
        if let Some(go_no_go) = &self.go_no_go {
            ensure_nonempty("go_no_go.rationale", &go_no_go.rationale)?;
            ensure_nonempty("go_no_go.decided_by", &go_no_go.decided_by)?;
            ensure!(
                valid_timestamp(&go_no_go.decided_at),
                "go_no_go.decided_at must be an ISO-like timezone-aware timestamp"
            );
        }
        Ok(())
    }

    fn lane(&self, objective: Objective) -> &LaneMeasurement {
        self.lanes
            .iter()
            .find(|lane| lane.objective == objective)
            .expect("validated measurements contain every objective")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CostRatio {
    pub observed_microcredits: u64,
    pub currency_unit: String,
    #[serde(flatten)]
    pub denominator: RatioDenominator,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RatioDenominator {
    ImportedCandidates(usize),
    AdmittedCandidates(usize),
}

#[derive(Debug, Clone, Serialize)]
pub struct CalibrationReport {
    pub objective: Objective,
    pub slice_candidates: usize,
    pub exported: usize,
    pub imported: usize,
    pub schema_valid: usize,
    pub rejected: usize,
    pub quarantined: usize,
    pub duplicates: usize,
    pub admitted: usize,
    pub admission_yield: Option<f64>,
    pub usage: UsageMeasurement,
    pub taxonomy_deficits: BTreeMap<String, usize>,
    pub semantic_diversity: ReportedMetric,
    pub lineage_conflicts: u64,
    pub failure_modes: Vec<String>,
    pub gaps: Vec<String>,
    pub measured: bool,
    pub measured_at: String,
    pub scaled_batches_unlocked: bool,
    pub scaled_batch_gate_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LaneReport {
    pub objective: Objective,
    pub planned: usize,
    pub exported: usize,
    pub imported: usize,
    pub schema_valid: usize,
    pub rejected: usize,
    pub quarantined: usize,
    pub duplicates: usize,
    pub admitted: Option<usize>,
    pub admission_yield: Option<f64>,
    pub remaining_to_initial_target: usize,
    pub pending_downstream_admission: Option<usize>,
    pub taxonomy_deficits: BTreeMap<String, usize>,
    pub taxonomy_deficit_cells: usize,
    pub taxonomy_deficit_rows: usize,
    pub semantic_diversity: Option<ReportedMetric>,
    pub lineage_conflicts: u64,
    pub failure_modes: Vec<String>,
    pub gaps: Vec<String>,
    pub mature_target_justified: Option<bool>,
    pub usage: UsageMeasurement,
}

#[derive(Debug, Clone, Serialize)]
pub struct TotalsReport {
    pub planned: usize,
    pub exported: usize,
    pub imported: usize,
    pub schema_valid: usize,
    pub rejected: usize,
    pub quarantined: usize,
    pub duplicates: usize,
    pub admitted: Option<usize>,
    pub admission_yield: Option<f64>,
    pub remaining_to_initial_target: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct BudgetReport {
    pub currency_unit: String,
    pub reserves_microcredits: u64,
    pub known_observed_microcredits: u64,
    pub observed_complete: bool,
    pub unknown_usage_events: u64,
    pub unreconciled_unknown_usage: bool,
    pub cost_per_imported_candidate: Option<CostRatio>,
    pub cost_per_admitted_candidate: Option<CostRatio>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PauseReport {
    pub configured_conditions: Vec<String>,
    pub recommended: bool,
    pub observed_conditions: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    Pass,
    Fail,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct EvidenceItem {
    pub criterion: String,
    pub status: EvidenceStatus,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GoNoGoEvidence {
    pub items: Vec<EvidenceItem>,
    pub owner_recorded_decision: Option<OwnerGoNoGo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExpandedCampaignReport {
    pub schema: String,
    pub measured_at: String,
    pub currency_unit: String,
    pub plan_basis: ExpandedCampaignPlan,
    pub scaled_batches_authorized: bool,
    pub scaled_batch_gate_reason: Option<String>,
    pub calibration: CalibrationReport,
    pub lanes: Vec<LaneReport>,
    pub totals: TotalsReport,
    pub budget: BudgetReport,
    pub pause: PauseReport,
    pub go_no_go_evidence: GoNoGoEvidence,
    pub admission_boundary: String,
}

fn admission_yield(admitted: usize, imported: usize) -> Option<f64> {
    if imported == 0 {
        None
    } else {
        Some(admitted as f64 / imported as f64)
    }
}

fn usage_unreconciled(usage: &UsageMeasurement) -> bool {
    usage.unreconciled_unknown_usage
        || (usage.unknown_usage_events > 0 && usage.reconciliation_reference.is_none())
}

pub fn build_expanded_report(
    config: &ExpandedCampaignConfig,
    authorization: Option<&OwnerAuthorization>,
    measurements: &ExpandedMeasurements,
) -> Result<ExpandedCampaignReport> {
    measurements.validate(config, authorization)?;
    let plan = build_expanded_plan(config, authorization)?;

    let calibration = &measurements.calibration;
    let preparation_complete = plan.readiness.preparation_complete;
    let calibration_measured = calibration.measured;
    let scaled_batches_authorized = preparation_complete && calibration_measured;
    let scaled_batch_gate_reason = Some(if !preparation_complete {
        "preparation_incomplete".to_string()
    } else if !calibration_measured {
        "calibration_slice_not_measured".to_string()
    } else {
        "none".to_string()
    })
    .filter(|reason| reason != "none");

    let calibration_report = CalibrationReport {
        objective: calibration.objective,
        slice_candidates: calibration.slice_candidates,
        exported: calibration.exported,
        imported: calibration.imported,
        schema_valid: calibration.schema_valid,
        rejected: calibration.rejected,
        quarantined: calibration.quarantined,
        duplicates: calibration.duplicates,
        admitted: calibration.admitted,
        admission_yield: admission_yield(calibration.admitted, calibration.imported),
        usage: calibration.usage.clone(),
        taxonomy_deficits: calibration.taxonomy_deficits.clone(),
        semantic_diversity: calibration.semantic_diversity.clone(),
        lineage_conflicts: calibration.lineage_conflicts,
        failure_modes: calibration.failure_modes.clone(),
        gaps: calibration.gaps.clone(),
        measured: calibration.measured,
        measured_at: calibration.measured_at.clone(),
        scaled_batches_unlocked: scaled_batches_authorized,
        scaled_batch_gate_reason: scaled_batch_gate_reason.clone(),
    };

    let mut lanes = Vec::with_capacity(Objective::ALL.len());
    for objective in Objective::ALL {
        let lane = measurements.lane(objective);
        let deficit_rows = checked_sum_usize(lane.taxonomy_deficits.values().copied())?;
        lanes.push(LaneReport {
            objective,
            planned: lane.planned,
            exported: lane.exported,
            imported: lane.imported,
            schema_valid: lane.schema_valid,
            rejected: lane.rejected,
            quarantined: lane.quarantined,
            duplicates: lane.duplicates,
            admitted: lane.admitted,
            admission_yield: lane
                .admitted
                .and_then(|admitted| admission_yield(admitted, lane.imported)),
            remaining_to_initial_target: lane.planned - lane.imported,
            pending_downstream_admission: lane.admitted.map(|admitted| lane.imported - admitted),
            taxonomy_deficits: lane.taxonomy_deficits.clone(),
            taxonomy_deficit_cells: lane.taxonomy_deficits.len(),
            taxonomy_deficit_rows: deficit_rows,
            semantic_diversity: lane.semantic_diversity.clone(),
            lineage_conflicts: lane.lineage_conflicts,
            failure_modes: lane.failure_modes.clone(),
            gaps: lane.gaps.clone(),
            mature_target_justified: lane.mature_target_justified,
            usage: lane.usage.clone(),
        });
    }

    let planned = checked_sum_usize(lanes.iter().map(|lane| lane.planned))?;
    let exported = checked_sum_usize(lanes.iter().map(|lane| lane.exported))?;
    let imported = checked_sum_usize(lanes.iter().map(|lane| lane.imported))?;
    let schema_valid = checked_sum_usize(lanes.iter().map(|lane| lane.schema_valid))?;
    let rejected = checked_sum_usize(lanes.iter().map(|lane| lane.rejected))?;
    let quarantined = checked_sum_usize(lanes.iter().map(|lane| lane.quarantined))?;
    let duplicates = checked_sum_usize(lanes.iter().map(|lane| lane.duplicates))?;
    let admitted_values: Vec<Option<usize>> = lanes.iter().map(|lane| lane.admitted).collect();
    let admitted = if admitted_values.iter().all(Option::is_some) {
        Some(checked_sum_usize(admitted_values.into_iter().flatten())?)
    } else {
        None
    };
    let totals = TotalsReport {
        planned,
        exported,
        imported,
        schema_valid,
        rejected,
        quarantined,
        duplicates,
        admitted,
        admission_yield: admitted.and_then(|value| admission_yield(value, imported)),
        remaining_to_initial_target: planned - imported,
    };

    let reserves_microcredits = checked_sum_u64(
        measurements
            .lanes
            .iter()
            .map(|lane| lane.usage.reserves_microcredits),
    )?;
    let observed_reported = measurements
        .lanes
        .iter()
        .filter(|lane| lane.usage.observed_microcredits.is_some())
        .count();
    let known_observed_microcredits = checked_sum_u64(
        measurements
            .lanes
            .iter()
            .filter_map(|lane| lane.usage.observed_microcredits),
    )?;
    let unknown_usage_events = checked_sum_u64(
        measurements
            .lanes
            .iter()
            .map(|lane| lane.usage.unknown_usage_events as u64),
    )?;
    let observed_complete = observed_reported == measurements.lanes.len()
        && unknown_usage_events == 0
        && measurements
            .lanes
            .iter()
            .all(|lane| !usage_unreconciled(&lane.usage));
    let currency_unit = measurements.currency_unit.clone();
    let cost_per_imported_candidate = if observed_complete && imported > 0 {
        Some(CostRatio {
            observed_microcredits: known_observed_microcredits,
            currency_unit: currency_unit.clone(),
            denominator: RatioDenominator::ImportedCandidates(imported),
        })
    } else {
        None
    };
    let cost_per_admitted_candidate = if observed_complete {
        match admitted {
            Some(admitted) if admitted > 0 => Some(CostRatio {
                observed_microcredits: known_observed_microcredits,
                currency_unit: currency_unit.clone(),
                denominator: RatioDenominator::AdmittedCandidates(admitted),
            }),
            _ => None,
        }
    } else {
        None
    };

    let unreconciled_unknown_usage = measurements
        .lanes
        .iter()
        .any(|lane| usage_unreconciled(&lane.usage))
        || usage_unreconciled(&measurements.calibration.usage);
    let budget = BudgetReport {
        currency_unit,
        reserves_microcredits,
        known_observed_microcredits,
        observed_complete,
        unknown_usage_events,
        unreconciled_unknown_usage,
        cost_per_imported_candidate,
        cost_per_admitted_candidate,
        note: "Lane usage totals are used to avoid double-counting the calibration slice, which is expected to be included in its lane measurement.".to_string(),
    };

    let mut observed_conditions = Vec::new();
    if unreconciled_unknown_usage {
        observed_conditions.push("unknown_usage_unreconciled".to_string());
    }
    let any_quarantined = quarantined > 0 || measurements.calibration.quarantined > 0;
    if any_quarantined {
        observed_conditions.push("quarantined_rows_present".to_string());
    }
    let any_lineage_conflict = lanes.iter().any(|lane| lane.lineage_conflicts > 0)
        || measurements.calibration.lineage_conflicts > 0;
    if any_lineage_conflict {
        observed_conditions.push("lineage_conflict_detected".to_string());
    }
    let any_taxonomy_deficit = lanes.iter().any(|lane| !lane.taxonomy_deficits.is_empty())
        || !measurements.calibration.taxonomy_deficits.is_empty();
    if any_taxonomy_deficit {
        observed_conditions.push("taxonomy_deficit_present".to_string());
    }
    if lanes
        .iter()
        .any(|lane| lane.mature_target_justified == Some(false))
    {
        observed_conditions.push("mature_corpus_target_not_justified".to_string());
    }
    if !calibration.measured {
        observed_conditions.push("calibration_slice_unmeasured".to_string());
    }
    let pause = PauseReport {
        configured_conditions: PAUSE_CONDITIONS
            .iter()
            .map(|value| (*value).to_string())
            .collect(),
        recommended: !observed_conditions.is_empty(),
        observed_conditions,
    };

    let (gate_reasons, auth_reasons) =
        validation_reasons(&config.blocking_gates, config, authorization);
    let mut evidence_items = Vec::new();
    evidence_items.push(EvidenceItem {
        criterion: "blocking_gates_resolved".to_string(),
        status: if gate_reasons.is_empty() {
            EvidenceStatus::Pass
        } else {
            EvidenceStatus::Fail
        },
        detail: if gate_reasons.is_empty() {
            "all blocking gates are closed or explicitly waived".to_string()
        } else {
            gate_reasons.join(", ")
        },
    });
    evidence_items.push(EvidenceItem {
        criterion: "owner_authorization_complete".to_string(),
        status: if auth_reasons.is_empty() {
            EvidenceStatus::Pass
        } else {
            EvidenceStatus::Fail
        },
        detail: if auth_reasons.is_empty() {
            "written owner authorization covers the configured objectives and batch sizes"
                .to_string()
        } else {
            auth_reasons.join(", ")
        },
    });
    evidence_items.push(EvidenceItem {
        criterion: "calibration_slice_measured".to_string(),
        status: if calibration.measured {
            EvidenceStatus::Pass
        } else {
            EvidenceStatus::Fail
        },
        detail: if calibration.measured {
            format!(
                "calibration slice admitted {} of {} imported candidates",
                calibration.admitted, calibration.imported
            )
        } else {
            "calibration slice has not been measured".to_string()
        },
    });
    evidence_items.push(EvidenceItem {
        criterion: "usage_observation_complete".to_string(),
        status: if observed_complete {
            EvidenceStatus::Pass
        } else {
            EvidenceStatus::Fail
        },
        detail: if observed_complete {
            "every lane reports independently observed usage with no unknown events".to_string()
        } else {
            format!(
                "{observed_reported} of {} lanes report observed usage; {unknown_usage_events} unknown usage events remain",
                measurements.lanes.len()
            )
        },
    });
    evidence_items.push(EvidenceItem {
        criterion: "unknown_usage_reconciled".to_string(),
        status: if unreconciled_unknown_usage {
            EvidenceStatus::Fail
        } else {
            EvidenceStatus::Pass
        },
        detail: if unreconciled_unknown_usage {
            "unknown usage remains unreconciled".to_string()
        } else {
            "no unreconciled unknown usage is reported".to_string()
        },
    });
    evidence_items.push(EvidenceItem {
        criterion: "lineage_conflicts_absent".to_string(),
        status: if any_lineage_conflict {
            EvidenceStatus::Fail
        } else {
            EvidenceStatus::Pass
        },
        detail: if any_lineage_conflict {
            "lineage conflicts are reported".to_string()
        } else {
            "no lineage conflicts are reported".to_string()
        },
    });
    evidence_items.push(EvidenceItem {
        criterion: "taxonomy_deficits_absent".to_string(),
        status: if any_taxonomy_deficit {
            EvidenceStatus::Fail
        } else {
            EvidenceStatus::Pass
        },
        detail: if any_taxonomy_deficit {
            "taxonomy deficits remain".to_string()
        } else {
            "no taxonomy deficits are reported".to_string()
        },
    });
    let admitted_lanes = lanes.iter().filter(|lane| lane.admitted.is_some()).count();
    evidence_items.push(EvidenceItem {
        criterion: "admission_yield_measured".to_string(),
        status: if admitted_lanes == lanes.len() {
            EvidenceStatus::Pass
        } else {
            EvidenceStatus::Unknown
        },
        detail: if admitted_lanes == lanes.len() {
            format!(
                "independent admission counts are present for all {} dataset objectives",
                lanes.len()
            )
        } else {
            format!(
                "independent admission counts are present for {admitted_lanes} of {} dataset objectives",
                lanes.len()
            )
        },
    });
    let justified = lanes
        .iter()
        .filter(|lane| lane.mature_target_justified == Some(true))
        .count();
    let unjustified = lanes
        .iter()
        .filter(|lane| lane.mature_target_justified == Some(false))
        .count();
    let unjustified_or_unknown_status = if unjustified > 0 {
        EvidenceStatus::Fail
    } else if justified == lanes.len() {
        EvidenceStatus::Pass
    } else {
        EvidenceStatus::Unknown
    };
    evidence_items.push(EvidenceItem {
        criterion: "mature_corpus_targets_justified".to_string(),
        status: unjustified_or_unknown_status,
        detail: format!(
            "{justified} of {} mature targets justified, {unjustified} not justified, {} unassessed",
            lanes.len(),
            lanes.len() - justified - unjustified
        ),
    });

    Ok(ExpandedCampaignReport {
        schema: EXPANDED_CAMPAIGN_REPORT_SCHEMA.to_string(),
        measured_at: measurements.measured_at.clone(),
        currency_unit: measurements.currency_unit.clone(),
        plan_basis: plan,
        scaled_batches_authorized,
        scaled_batch_gate_reason,
        calibration: calibration_report,
        lanes,
        totals,
        budget,
        pause,
        go_no_go_evidence: GoNoGoEvidence {
            items: evidence_items,
            owner_recorded_decision: measurements.go_no_go.clone(),
        },
        admission_boundary: ADMISSION_BOUNDARY.to_string(),
    })
}

pub fn parse_expanded_campaign_config(bytes: &[u8]) -> Result<ExpandedCampaignConfig> {
    let config: ExpandedCampaignConfig =
        serde_json::from_slice(bytes).context("invalid expanded campaign config JSON")?;
    config.validate()?;
    Ok(config)
}

pub fn parse_owner_authorization(bytes: &[u8]) -> Result<OwnerAuthorization> {
    let authorization: OwnerAuthorization =
        serde_json::from_slice(bytes).context("invalid expanded campaign authorization JSON")?;
    authorization.validate()?;
    Ok(authorization)
}

pub fn parse_expanded_measurements(bytes: &[u8]) -> Result<ExpandedMeasurements> {
    let measurements: ExpandedMeasurements =
        serde_json::from_slice(bytes).context("invalid expanded campaign measurements JSON")?;
    Ok(measurements)
}

pub fn read_expanded_campaign_config(path: &Path) -> Result<ExpandedCampaignConfig> {
    let bytes =
        std::fs::read(path).with_context(|| format!("failed to read config {}", path.display()))?;
    parse_expanded_campaign_config(&bytes)
        .with_context(|| format!("invalid expanded campaign config {}", path.display()))
}

pub fn read_owner_authorization(path: &Path) -> Result<OwnerAuthorization> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("failed to read authorization {}", path.display()))?;
    parse_owner_authorization(&bytes)
        .with_context(|| format!("invalid expanded campaign authorization {}", path.display()))
}

pub fn read_expanded_measurements(path: &Path) -> Result<ExpandedMeasurements> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("failed to read measurements {}", path.display()))?;
    parse_expanded_measurements(&bytes)
        .with_context(|| format!("invalid expanded campaign measurements {}", path.display()))
}
