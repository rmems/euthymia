//! Input and report types for offline diversity and lineage verification.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Generation or consumption lane a corpus document belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    SftSingleTurn,
    SftMultiTurn,
    Dpo,
    Retrieval,
    Development,
    Evaluation,
}

impl Lane {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SftSingleTurn => "sft_single_turn",
            Self::SftMultiTurn => "sft_multi_turn",
            Self::Dpo => "dpo",
            Self::Retrieval => "retrieval",
            Self::Development => "development",
            Self::Evaluation => "evaluation",
        }
    }
}

/// Authorized split membership for a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    Train,
    Validation,
    Development,
    Evaluation,
    SealedBenchmark,
    Retrieval,
}

impl Split {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Train => "train",
            Self::Validation => "validation",
            Self::Development => "development",
            Self::Evaluation => "evaluation",
            Self::SealedBenchmark => "sealed_benchmark",
            Self::Retrieval => "retrieval",
        }
    }

    /// Splits whose rows are intended for training or model selection.
    pub fn is_training(self) -> bool {
        matches!(self, Self::Train | Self::Validation)
    }

    /// Protected reference splits that must never be reachable from training.
    pub fn is_reference(self) -> bool {
        matches!(self, Self::Evaluation | Self::SealedBenchmark)
    }

    /// Exposed development or demonstration material.
    pub fn is_exposed(self) -> bool {
        matches!(self, Self::Development)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogueRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DialogueTurn {
    pub role: DialogueRole,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub evidence_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactStatus {
    #[default]
    Active,
    Superseded,
    Retracted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredFact {
    pub fact_id: String,
    pub value: String,
    #[serde(default)]
    pub status: FactStatus,
    #[serde(default)]
    pub supersedes: Option<String>,
    #[serde(default)]
    pub evidence_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatternLabel {
    pub label: String,
    #[serde(default)]
    pub evidence_ids: Vec<String>,
}

/// One auditable corpus document: a prompt/response pair plus optional
/// multi-turn dialogue, structured scenario views, and lineage metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiversityDoc {
    pub id: String,
    pub lane: Lane,
    pub split: Split,
    #[serde(default)]
    pub lineage_id: Option<String>,
    #[serde(default)]
    pub storyline_id: Option<String>,
    #[serde(default)]
    pub episode_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub family: Option<String>,
    #[serde(default)]
    pub taxonomy_cell: Option<String>,
    #[serde(default)]
    pub generation_batch: Option<String>,
    #[serde(default)]
    pub teacher_task_sha256: Option<String>,
    #[serde(default)]
    pub artifact_sha256: Option<String>,
    #[serde(default)]
    pub source_ids: Vec<String>,
    pub prompt: String,
    pub response: String,
    #[serde(default)]
    pub rejected_response: Option<String>,
    #[serde(default)]
    pub dialogue: Vec<DialogueTurn>,
    #[serde(default)]
    pub scenario_facts: Vec<String>,
    #[serde(default)]
    pub coping_actions: Vec<String>,
    #[serde(default)]
    pub emotional_reactions: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<Evidence>,
    #[serde(default)]
    pub facts: Vec<DeclaredFact>,
    #[serde(default)]
    pub pattern_labels: Vec<PatternLabel>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotKind {
    Name,
    Age,
    Location,
    Date,
    Number,
}

impl SlotKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Age => "age",
            Self::Location => "location",
            Self::Date => "date",
            Self::Number => "number",
        }
    }
}

/// Classification of an evaluated document pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlapClass {
    Exact,
    NormalizedDuplicate,
    SuperficialVariant,
    RelatedSibling,
    NearDuplicate,
    RepeatedResponseStructure,
    Review,
    Distinct,
}

impl OverlapClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::NormalizedDuplicate => "normalized_duplicate",
            Self::SuperficialVariant => "superficial_variant",
            Self::RelatedSibling => "related_sibling",
            Self::NearDuplicate => "near_duplicate",
            Self::RepeatedResponseStructure => "repeated_response_structure",
            Self::Review => "review",
            Self::Distinct => "distinct",
        }
    }

    /// Classes that represent duplicate or near-duplicate content.
    pub fn is_content_overlap(self) -> bool {
        matches!(
            self,
            Self::Exact
                | Self::NormalizedDuplicate
                | Self::SuperficialVariant
                | Self::NearDuplicate
                | Self::RepeatedResponseStructure
        )
    }

    /// Classes that link documents through shared storyline or lineage.
    pub fn is_linked(self) -> bool {
        matches!(self, Self::RelatedSibling)
    }
}

/// Thresholds are explicit so reports can show sensitivity instead of
/// presenting one cutoff as objective truth.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Thresholds {
    /// Combined content-token and 3-gram shingle similarity at or above which a
    /// pair is treated as a semantic near-duplicate.
    pub near_duplicate: f64,
    /// Similarity at or above which a pair is routed to independent review.
    pub review: f64,
    /// Share of rows sharing one response-structure signature at or above
    /// which template collapse is flagged.
    pub template_collapse: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            near_duplicate: 0.62,
            review: 0.42,
            template_collapse: 0.20,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AuditPolicy {
    pub revoked_sources: Vec<String>,
    pub exposed_sources: Vec<String>,
    pub thresholds: Thresholds,
    pub max_report_entries: usize,
    pub sensitivity_scales: Vec<f64>,
}

impl Default for AuditPolicy {
    fn default() -> Self {
        Self {
            revoked_sources: Vec::new(),
            exposed_sources: Vec::new(),
            thresholds: Thresholds::default(),
            max_report_entries: 200,
            sensitivity_scales: vec![0.8, 0.9, 1.0, 1.1, 1.25],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuarantineReason {
    HoldoutCollision,
    ExposedDevelopmentMaterial,
    ExposedSourceDerivative,
    RevokedSource,
    LineageLeak,
    DuplicateInTraining,
}

impl QuarantineReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HoldoutCollision => "holdout_collision",
            Self::ExposedDevelopmentMaterial => "exposed_development_material",
            Self::ExposedSourceDerivative => "exposed_source_derivative",
            Self::RevokedSource => "revoked_source",
            Self::LineageLeak => "lineage_leak",
            Self::DuplicateInTraining => "duplicate_in_training",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineageFindingCode {
    LineageCollision,
    SplitCohesionViolation,
    NearDuplicateHistory,
    CrossSessionContamination,
    ContradictoryFacts,
    InvalidSupersession,
    MissingEvidence,
    UnsupportedPatternLabel,
}

impl LineageFindingCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LineageCollision => "lineage_collision",
            Self::SplitCohesionViolation => "split_cohesion_violation",
            Self::NearDuplicateHistory => "near_duplicate_history",
            Self::CrossSessionContamination => "cross_session_contamination",
            Self::ContradictoryFacts => "contradictory_facts",
            Self::InvalidSupersession => "invalid_supersession",
            Self::MissingEvidence => "missing_evidence",
            Self::UnsupportedPatternLabel => "unsupported_pattern_label",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingSeverity {
    Info,
    Review,
    Violation,
}

impl FindingSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Review => "review",
            Self::Violation => "violation",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineageFinding {
    pub code: LineageFindingCode,
    pub severity: FindingSeverity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    pub doc_ids: Vec<String>,
    pub detail: String,
}

impl LineageFinding {
    pub fn new(
        code: LineageFindingCode,
        severity: FindingSeverity,
        scope: Option<String>,
        mut doc_ids: Vec<String>,
        detail: String,
    ) -> Self {
        doc_ids.sort();
        doc_ids.dedup();
        Self {
            code,
            severity,
            scope,
            doc_ids,
            detail,
        }
    }
}

/// Convenience container for a set of slots. Kept as a type alias so report
/// fields serialize as plain arrays.
pub type SlotSet = BTreeSet<SlotKind>;
