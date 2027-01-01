//! Offline scenario-lineage and semantic-diversity verification for euthymia.
//!
//! This crate audits SFT, DPO, retrieval, development, and evaluation corpora
//! for duplicates, superficial variants, near-duplicates, repeated response
//! structures, template collapse, evaluation contamination, and grouped
//! lineage violations. It is deterministic, offline, and advisory: reports
//! surface quarantine candidates and unresolved review queues without deleting
//! or rewriting records.

pub mod audit;
pub mod calibration;
mod features;
pub mod lineage;
pub mod model;
pub mod normalize;

pub use audit::{
    AUDIT_REPORT_SCHEMA, AuditReport, AuditStats, CorpusSummary, LineageReport, PairMatch,
    PairReport, QuarantineEntry, QuarantineReport, RepeatedPhrase, RepetitionReport,
    RepetitionStats, ReviewEntry, ReviewReport, RiskReport, SiblingPair, TemplateCollapseEntry,
    ThresholdSensitivityRow, audit, round4,
};
pub use calibration::{
    CALIBRATION_SCHEMA, CalibrationFixture, CalibrationMismatch, CalibrationReport, ExpectedPair,
    ExpectedQuarantine, run_calibration,
};
pub use features::{derive_lineage_id, effective_lineage_id};
pub use lineage::{
    HandoffStage, LINEAGE_HANDOFF_SCHEMA, LedgerEntry, LineageError, LineageHandoff, LineageLedger,
    LineageMetadata, LineageUpdate, validate_lineage_groups,
};
pub use model::{
    AuditPolicy, DeclaredFact, DialogueRole, DialogueTurn, DiversityDoc, Evidence, FactStatus,
    FindingSeverity, Lane, LineageFinding, LineageFindingCode, OverlapClass, PatternLabel,
    QuarantineReason, SlotKind, Split, Thresholds,
};
pub use normalize::{
    PromptSkeleton, normalize_text, normalized_tokens, prompt_skeleton, prompt_skeleton_sha256,
    response_template_signature, sha256_hex,
};
