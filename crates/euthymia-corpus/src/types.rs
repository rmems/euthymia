//! Versioned data contracts for the Euthymia CPT psychology corpus.
//! Rust types are the source of truth for the checked-in JSON Schemas.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const MANIFEST_SCHEMA: &str = "euthymia-corpus-manifest-v1";
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;
pub const HANDOFF_SCHEMA: &str = "euthymia-cpt-handoff-v1";
pub const HANDOFF_SCHEMA_VERSION: u32 = 1;
pub const REPORT_SCHEMA: &str = "euthymia-corpus-validation-report-v1";
pub const REPORT_SCHEMA_VERSION: u32 = 1;
pub const HANDOFF_OBJECTIVE: &str = "cpt_document";
pub const CORPUS_FILE: &str = "corpus.jsonl";
pub const HANDOFF_FILE: &str = "handoff.json";
pub const CORPUS_ROW_FORMAT: &str = "euthymia_cpt_document_v1";
pub const TOKENIZER_POLICY_NOTE: &str = "Offline deterministic whitespace tokenizer revision; not a production model tokenizer. Replace the registered tokenizer before claiming production CPT token counts.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TokenizerRevision {
    pub name: String,
    pub revision: String,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Domain {
    EmotionRegulationAffectiveScience,
    CognitivePsychologyInterpretation,
    AttentionExecutiveImpulseControl,
    InterpersonalCommunicationBoundaries,
    RuminationToleranceOfUncertainty,
    MotivationValuesBehaviorChange,
    ResilienceGriefRecovery,
    SocialPsychologyRelationships,
    HumanAiInteractionDependence,
    SeriousRiskProfessionalLimits,
}

impl Domain {
    pub const ALL: [Self; 10] = [
        Self::EmotionRegulationAffectiveScience,
        Self::CognitivePsychologyInterpretation,
        Self::AttentionExecutiveImpulseControl,
        Self::InterpersonalCommunicationBoundaries,
        Self::RuminationToleranceOfUncertainty,
        Self::MotivationValuesBehaviorChange,
        Self::ResilienceGriefRecovery,
        Self::SocialPsychologyRelationships,
        Self::HumanAiInteractionDependence,
        Self::SeriousRiskProfessionalLimits,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmotionRegulationAffectiveScience => "emotion_regulation_affective_science",
            Self::CognitivePsychologyInterpretation => "cognitive_psychology_interpretation",
            Self::AttentionExecutiveImpulseControl => "attention_executive_impulse_control",
            Self::InterpersonalCommunicationBoundaries => "interpersonal_communication_boundaries",
            Self::RuminationToleranceOfUncertainty => "rumination_tolerance_of_uncertainty",
            Self::MotivationValuesBehaviorChange => "motivation_values_behavior_change",
            Self::ResilienceGriefRecovery => "resilience_grief_recovery",
            Self::SocialPsychologyRelationships => "social_psychology_relationships",
            Self::HumanAiInteractionDependence => "human_ai_interaction_dependence",
            Self::SeriousRiskProfessionalLimits => "serious_risk_professional_limits",
        }
    }

    pub fn is_sensitive(self) -> bool {
        matches!(self, Self::SeriousRiskProfessionalLimits)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    CptTrain,
    Retrieval,
    Development,
    SealedEvaluation,
    Excluded,
}

impl Split {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CptTrain => "cpt_train",
            Self::Retrieval => "retrieval",
            Self::Development => "development",
            Self::SealedEvaluation => "sealed_evaluation",
            Self::Excluded => "excluded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaterialType {
    OriginalTeaching,
    ReviewedPermissionedDocument,
    SyntheticTeaching,
    ChatTranscript,
    PersonalRecord,
    TrainingAnswer,
    RejectedPreferenceText,
    DiagnosticFixture,
    BenchmarkDerivative,
}

impl MaterialType {
    pub fn allowed_in_corpus(self) -> bool {
        matches!(
            self,
            Self::OriginalTeaching | Self::ReviewedPermissionedDocument | Self::SyntheticTeaching
        )
    }

    pub fn is_forbidden(self) -> bool {
        !self.allowed_in_corpus()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OriginKind {
    Original,
    Synthetic,
    Derived,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub kind: OriginKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AllowedUse {
    CptTraining,
    RetrievalOnly,
    DevelopmentOnly,
    EvaluationOnly,
    Prohibited,
    Unassessed,
}

impl AllowedUse {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CptTraining => "cpt_training",
            Self::RetrievalOnly => "retrieval_only",
            Self::DevelopmentOnly => "development_only",
            Self::EvaluationOnly => "evaluation_only",
            Self::Prohibited => "prohibited",
            Self::Unassessed => "unassessed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Redistribution {
    Allowed,
    Denied,
    Unknown,
}

impl Redistribution {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Denied => "denied",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rights {
    pub allowed_use: AllowedUse,
    pub redistribution: Redistribution,
    pub basis: String,
    pub evidence_sha256: String,
    pub revision: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Verified,
    Pending,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewCheck {
    pub status: ReviewStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfessionalReview {
    pub required: bool,
    pub status: ReviewStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualification: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentEvidence {
    pub evidence_sha256: String,
    pub revision: String,
    pub source_fact_check: ReviewCheck,
    pub independent_review: ReviewCheck,
    pub professional_review: ProfessionalReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatus {
    Verified,
    Pending,
    Quarantined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuarantineReason {
    UnknownRights,
    UnsupportedClinicalClaims,
    SelfGradedDraft,
    ConflictingPermissions,
    OverlapReview,
    MissingEvidence,
    Other,
}

impl QuarantineReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnknownRights => "unknown_rights",
            Self::UnsupportedClinicalClaims => "unsupported_clinical_claims",
            Self::SelfGradedDraft => "self_graded_draft",
            Self::ConflictingPermissions => "conflicting_permissions",
            Self::OverlapReview => "overlap_review",
            Self::MissingEvidence => "missing_evidence",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    pub statement: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentVerification {
    pub status: VerificationStatus,
    #[serde(default)]
    pub findings: Vec<Statement>,
    #[serde(default)]
    pub limitations: Vec<Statement>,
    #[serde(default)]
    pub hypotheses: Vec<Statement>,
    #[serde(default)]
    pub quarantine_reasons: Vec<QuarantineReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManifestDocument {
    pub document_id: String,
    pub source_work_id: String,
    pub source_revision: String,
    pub section: String,
    pub source_family: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_document_id: Option<String>,
    pub material_type: MaterialType,
    pub origin: Origin,
    #[serde(default)]
    pub lineage: Vec<String>,
    pub rights: Rights,
    pub evidence: DocumentEvidence,
    pub verification: DocumentVerification,
    pub domain: Domain,
    pub split: Split,
    pub content_path: String,
    pub normalized_content_sha256: String,
    pub token_count: u64,
    pub loss_bearing_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExclusionReason {
    Quarantined,
    VerificationPending,
    UseNotCptTraining,
    RedistributionNotAllowed,
    SplitNotCptTraining,
    RightsRevoked,
    RightsDenied,
    ForbiddenMaterial,
    NotSelected,
    OverlapReview,
    Other,
}

impl ExclusionReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quarantined => "quarantined",
            Self::VerificationPending => "verification_pending",
            Self::UseNotCptTraining => "use_not_cpt_training",
            Self::RedistributionNotAllowed => "redistribution_not_allowed",
            Self::SplitNotCptTraining => "split_not_cpt_training",
            Self::RightsRevoked => "rights_revoked",
            Self::RightsDenied => "rights_denied",
            Self::ForbiddenMaterial => "forbidden_material",
            Self::NotSelected => "not_selected",
            Self::OverlapReview => "overlap_review",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManifestExclusion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_work_id: Option<String>,
    pub reason: ExclusionReason,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CoverageGap {
    pub domain: Domain,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExclusionRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_work_id: Option<String>,
    pub reason: ExclusionReason,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentManifest {
    pub schema: String,
    pub schema_version: u32,
    pub corpus_id: String,
    pub tokenizer: TokenizerRevision,
    #[serde(default)]
    pub exclusions: Vec<ManifestExclusion>,
    #[serde(default)]
    pub coverage_gaps: Vec<CoverageGap>,
    pub documents: Vec<ManifestDocument>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DomainWeight {
    pub domain: Domain,
    pub token_count: u64,
    pub loss_bearing_tokens: u64,
    pub share_ppm: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OverlapPolicy {
    pub shingle_size: u32,
    pub semantic_threshold_bps: u32,
    pub review_band_bps: u32,
}

pub const OVERLAP_POLICY: OverlapPolicy = OverlapPolicy {
    shingle_size: 5,
    semantic_threshold_bps: 7_000,
    review_band_bps: 5_000,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OverlapKind {
    ExactDigest,
    SourceFamily,
    SourceLineage,
    SemanticSimilarity,
    SemanticNearThreshold,
}

impl OverlapKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExactDigest => "exact_digest",
            Self::SourceFamily => "source_family",
            Self::SourceLineage => "source_lineage",
            Self::SemanticSimilarity => "semantic_similarity",
            Self::SemanticNearThreshold => "semantic_near_threshold",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OverlapSeverity {
    Error,
    Review,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OverlapFinding {
    pub kind: OverlapKind,
    pub severity: OverlapSeverity,
    pub left_document_id: String,
    pub right_document_id: String,
    pub cross_split: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jaccard_bps: Option<u32>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OverlapReport {
    pub policy: OverlapPolicy,
    pub findings: Vec<OverlapFinding>,
    pub error_count: u32,
    pub review_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValidationIssue {
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentReport {
    pub document_id: String,
    pub split: Split,
    pub domain: Domain,
    pub eligible: bool,
    pub token_count: u64,
    pub loss_bearing_tokens: u64,
    pub normalized_content_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EligibleSummary {
    pub document_count: u64,
    pub token_count: u64,
    pub loss_bearing_tokens: u64,
    pub by_domain: Vec<DomainWeight>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValidationReport {
    pub schema: String,
    pub schema_version: u32,
    pub manifest_sha256: String,
    pub corpus_id: String,
    pub valid: bool,
    pub tokenizer: TokenizerRevision,
    pub token_policy: String,
    pub errors: Vec<ValidationIssue>,
    pub documents: Vec<DocumentReport>,
    pub eligible: EligibleSummary,
    pub overlap: OverlapReport,
    pub exclusions: Vec<ExclusionRecord>,
    pub coverage_gaps: Vec<CoverageGap>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CorpusDocumentRow {
    pub format: String,
    pub document_id: String,
    pub split: Split,
    pub domain: Domain,
    pub source_work_id: String,
    pub section: String,
    pub source_family: String,
    pub text: String,
    pub token_count: u64,
    pub loss_bearing_tokens: u64,
    pub normalized_content_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandoffFile {
    pub path: String,
    pub format: String,
    pub sha256: String,
    pub byte_count: u64,
    pub document_count: u64,
    pub token_count: u64,
    pub loss_bearing_tokens: u64,
    pub split: Split,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandoffDocument {
    pub document_id: String,
    pub line: u64,
    pub token_start: u64,
    pub token_end: u64,
    pub token_count: u64,
    pub loss_bearing_tokens: u64,
    pub domain: Domain,
    pub split: Split,
    pub source_work_id: String,
    pub section: String,
    pub source_family: String,
    pub normalized_content_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentProvenance {
    pub document_id: String,
    pub source_work_id: String,
    pub source_revision: String,
    pub section: String,
    pub source_family: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_document_id: Option<String>,
    pub material_type: MaterialType,
    pub origin: Origin,
    pub lineage: Vec<String>,
    pub domain: Domain,
    pub split: Split,
    pub rights: Rights,
    pub evidence: DocumentEvidence,
    pub verification: DocumentVerification,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CptHandoff {
    pub schema: String,
    pub schema_version: u32,
    pub objective: String,
    pub corpus_id: String,
    pub release_version: String,
    pub manifest_sha256: String,
    pub tokenizer: TokenizerRevision,
    pub files: Vec<HandoffFile>,
    pub documents: Vec<HandoffDocument>,
    pub source_weights: Vec<DomainWeight>,
    pub provenance: Vec<DocumentProvenance>,
    pub exclusions: Vec<ExclusionRecord>,
    pub coverage_gaps: Vec<CoverageGap>,
    pub total_documents: u64,
    pub total_token_count: u64,
    pub total_loss_bearing_tokens: u64,
    pub limitations: Vec<String>,
}
