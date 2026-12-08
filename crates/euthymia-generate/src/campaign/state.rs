use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::plan::SlotBlueprint;
use crate::sha256_hex;

pub const CAMPAIGN_STATE_SCHEMA: &str = "euthymia-campaign-state-v1";
pub const CAMPAIGN_BATCH_SCHEMA: &str = "euthymia-campaign-batch-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneStatus {
    Planned,
    Written,
    Exported,
    Imported,
    Rejected,
    Duplicate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskState {
    pub task_id: String,
    pub slot_index: usize,
    pub scenario_id: String,
    pub teacher_scenario_id: String,
    pub lineage_id: String,
    pub taxonomy_cell: String,
    pub family: String,
    pub primary_competency: String,
    pub difficulty: String,
    pub procedural_status: LaneStatus,
    pub teacher_status: LaneStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub procedural_content_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub procedural_normalized_content_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teacher_content_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teacher_normalized_content_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection_reason: Option<String>,
}

impl TaskState {
    pub fn from_slot(slot: &SlotBlueprint, campaign_id: &str) -> Self {
        Self {
            task_id: slot.task_id(campaign_id),
            slot_index: slot.index,
            scenario_id: slot.scenario_id(),
            teacher_scenario_id: slot.teacher_scenario_id(),
            lineage_id: slot.lineage_id(),
            taxonomy_cell: slot.taxonomy_cell(),
            family: slot.family.as_str().to_string(),
            primary_competency: slot.primary.as_str().to_string(),
            difficulty: serde_json::to_value(slot.difficulty)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_else(|| format!("{:?}", slot.difficulty)),
            procedural_status: LaneStatus::Planned,
            teacher_status: LaneStatus::Planned,
            procedural_content_sha256: None,
            procedural_normalized_content_sha256: None,
            teacher_content_sha256: None,
            teacher_normalized_content_sha256: None,
            rejection_reason: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedArtifactState {
    pub artifact_sha256: String,
    pub manifest_sha256: String,
    pub provider_evidence_sha256: Option<String>,
    pub rights_snapshot_sha256: String,
    pub quarantined: bool,
    pub training_or_export_approved: bool,
    pub imported_records: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchState {
    pub schema: String,
    pub generation: u64,
    pub campaign_id: String,
    pub batch_id: String,
    pub slot_start: usize,
    pub slot_end: usize,
    pub tasks: Vec<TaskState>,
    pub exported_artifact_sha256: Option<String>,
    #[serde(default)]
    pub export_reserve_microcredits: Option<u64>,
    #[serde(default)]
    pub imported_artifacts: Vec<ImportedArtifactState>,
    pub quarantined: bool,
    #[serde(default)]
    pub training_or_export_approved: bool,
    pub rights_snapshot_sha256: Option<String>,
    #[serde(default)]
    pub rejected_artifact_rows: usize,
    #[serde(default)]
    pub duplicate_artifact_rows: usize,
}

impl BatchState {
    pub fn new(campaign_id: &str, batch_id: &str, slots: &[SlotBlueprint]) -> Self {
        Self {
            schema: CAMPAIGN_BATCH_SCHEMA.to_string(),
            generation: 0,
            campaign_id: campaign_id.to_string(),
            batch_id: batch_id.to_string(),
            slot_start: slots.first().map(|slot| slot.index).unwrap_or(0),
            slot_end: slots.last().map(|slot| slot.index + 1).unwrap_or(0),
            tasks: slots
                .iter()
                .map(|slot| TaskState::from_slot(slot, campaign_id))
                .collect(),
            exported_artifact_sha256: None,
            export_reserve_microcredits: None,
            imported_artifacts: Vec::new(),
            quarantined: false,
            training_or_export_approved: false,
            rights_snapshot_sha256: None,
            rejected_artifact_rows: 0,
            duplicate_artifact_rows: 0,
        }
    }

    pub(crate) fn count(&self, select: fn(&TaskState) -> LaneStatus, status: LaneStatus) -> usize {
        self.tasks
            .iter()
            .filter(|task| select(task) == status)
            .count()
    }

    pub fn status(&self) -> &'static str {
        let total = self.tasks.len();
        let imported = self.count(|task| task.teacher_status, LaneStatus::Imported);
        let exported = self.count(|task| task.teacher_status, LaneStatus::Exported);
        let written = self.count(|task| task.procedural_status, LaneStatus::Written);
        if imported == total && total > 0 {
            "imported"
        } else if imported > 0 {
            "partially_imported"
        } else if exported > 0 {
            "exported"
        } else if written > 0 {
            "procedural_written"
        } else if self.rejected_artifact_rows > 0 {
            "rejected"
        } else {
            "planned"
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchSummary {
    pub batch_id: String,
    pub slot_start: usize,
    pub slot_end: usize,
    pub status: String,
    pub task_count: usize,
    #[serde(default)]
    pub checkpoint_generation: u64,
    #[serde(default)]
    pub attempted: usize,
    pub procedural_written: usize,
    pub exported: usize,
    pub imported: usize,
    pub rejected: usize,
    pub duplicate: usize,
    pub quarantined: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerEntry {
    pub sequence: u64,
    pub kind: String,
    pub batch_id: Option<String>,
    pub amount_microcredits: Option<u64>,
    pub currency_unit: String,
    pub source: String,
    pub timestamp: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Telemetry {
    pub planned: usize,
    #[serde(default)]
    pub attempted: usize,
    pub procedural_written: usize,
    pub exported: usize,
    pub imported: usize,
    pub schema_valid: usize,
    pub duplicates: usize,
    pub rejected: usize,
    pub pending_review: usize,
    #[serde(default)]
    pub independently_verified: Option<usize>,
    #[serde(default)]
    pub independently_admitted: Option<usize>,
    pub quota_deficits: BTreeMap<String, usize>,
    pub rejection_reasons: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditEvent {
    pub sequence: u64,
    pub kind: String,
    pub batch_id: Option<String>,
    pub detail: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CampaignState {
    pub schema: String,
    pub generation: u64,
    pub campaign_id: String,
    pub config_sha256: String,
    pub template_sha256: String,
    pub taxonomy_sha256: String,
    pub contract_sha256: String,
    pub target_candidates: usize,
    pub batch_size: usize,
    pub batch_count: usize,
    pub created_at: String,
    pub batches: Vec<BatchSummary>,
    pub artifact_index: BTreeMap<String, String>,
    pub normalized_content_index: BTreeMap<String, String>,
    pub ledger: Vec<LedgerEntry>,
    #[serde(default)]
    pub audit_events: Vec<AuditEvent>,
    pub telemetry: Telemetry,
}

pub struct InputHashes {
    pub config_sha256: String,
    pub template_sha256: String,
    pub taxonomy_sha256: String,
    pub contract_sha256: String,
}

impl InputHashes {
    pub fn campaign_id(&self) -> String {
        sha256_hex(
            format!(
                "config:{}\ntemplate:{}\ntaxonomy:{}\ncontract:{}\n",
                self.config_sha256,
                self.template_sha256,
                self.taxonomy_sha256,
                self.contract_sha256
            )
            .as_bytes(),
        )
    }
}
