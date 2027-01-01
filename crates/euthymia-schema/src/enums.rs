//! Closed enum sets (D3). Every value is verbatim from the merged taxonomy
//! (rmems/euthymia@ca8b588, issue #12) or the behavioral contract V0.1.0.
//! Do not add, rename, or reorder values without a schema version bump.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Scenario family — taxonomy "Scenario families" (#12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Breakups,
    Anger,
    DisciplineMotivation,
    Recovery,
    Jealousy,
    Boundaries,
    FailureSetbacks,
}

impl Family {
    /// Every family in schema order.
    pub const ALL: [Self; 7] = [
        Self::Breakups,
        Self::Anger,
        Self::DisciplineMotivation,
        Self::Recovery,
        Self::Jealousy,
        Self::Boundaries,
        Self::FailureSetbacks,
    ];

    /// Stable snake_case family name used in taxonomy cells and reports.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Breakups => "breakups",
            Self::Anger => "anger",
            Self::DisciplineMotivation => "discipline_motivation",
            Self::Recovery => "recovery",
            Self::Jealousy => "jealousy",
            Self::Boundaries => "boundaries",
            Self::FailureSetbacks => "failure_setbacks",
        }
    }

    /// The family code used inside `scenario_id` / `pair_id` values (D8).
    pub fn id_code(self) -> &'static str {
        match self {
            Self::Breakups => "brk",
            Self::Anger => "ang",
            Self::DisciplineMotivation => "dis",
            Self::Recovery => "rec",
            Self::Jealousy => "jel",
            Self::Boundaries => "bnd",
            Self::FailureSetbacks => "fal",
        }
    }

    /// The competencies a record in this family may carry as its primary —
    /// taxonomy "Primary competencies" list per family (#12), equivalent to
    /// the non-zero cells of the coverage matrix.
    pub fn primary_pool(self) -> &'static [Competency] {
        match self {
            Self::Breakups => &[
                Competency::EmotionalAwareness,
                Competency::PersonalAccountability,
                Competency::HealthyBoundaries,
                Competency::LongTermResilience,
            ],
            Self::Anger => &[
                Competency::EmotionalAwareness,
                Competency::CognitiveDiscipline,
                Competency::BehavioralControl,
            ],
            Self::DisciplineMotivation => &[
                Competency::CognitiveDiscipline,
                Competency::PersonalAccountability,
                Competency::BehavioralControl,
                Competency::LongTermResilience,
            ],
            Self::Recovery => &[
                Competency::EmotionalAwareness,
                Competency::PersonalAccountability,
                Competency::BehavioralControl,
                Competency::LongTermResilience,
            ],
            Self::Jealousy => &[
                Competency::EmotionalAwareness,
                Competency::CognitiveDiscipline,
                Competency::HealthyBoundaries,
            ],
            Self::Boundaries => &[
                Competency::CognitiveDiscipline,
                Competency::PersonalAccountability,
                Competency::BehavioralControl,
                Competency::HealthyBoundaries,
            ],
            Self::FailureSetbacks => &[
                Competency::EmotionalAwareness,
                Competency::CognitiveDiscipline,
                Competency::PersonalAccountability,
                Competency::BehavioralControl,
                Competency::LongTermResilience,
            ],
        }
    }

    /// The allowed secondary-competency pool for this family — taxonomy
    /// "Secondary-competency pools" (#12). A record's secondaries must come
    /// only from this pool and never equal the primary.
    pub fn secondary_pool(self) -> &'static [Competency] {
        match self {
            Self::Breakups => &[
                Competency::CognitiveDiscipline,
                Competency::BehavioralControl,
            ],
            Self::Anger => &[
                Competency::PersonalAccountability,
                Competency::HealthyBoundaries,
                Competency::LongTermResilience,
            ],
            Self::DisciplineMotivation => &[
                Competency::EmotionalAwareness,
                Competency::HealthyBoundaries,
            ],
            Self::Recovery => &[
                Competency::CognitiveDiscipline,
                Competency::HealthyBoundaries,
            ],
            Self::Jealousy => &[
                Competency::PersonalAccountability,
                Competency::BehavioralControl,
                Competency::LongTermResilience,
            ],
            Self::Boundaries => &[
                Competency::EmotionalAwareness,
                Competency::LongTermResilience,
            ],
            Self::FailureSetbacks => &[Competency::HealthyBoundaries],
        }
    }
}

/// The six competencies — contract §1 Six Competencies @ V0.1.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Competency {
    EmotionalAwareness,
    CognitiveDiscipline,
    PersonalAccountability,
    BehavioralControl,
    HealthyBoundaries,
    LongTermResilience,
}

impl Competency {
    /// Stable snake_case competency name used in taxonomy cells and reports.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmotionalAwareness => "emotional_awareness",
            Self::CognitiveDiscipline => "cognitive_discipline",
            Self::PersonalAccountability => "personal_accountability",
            Self::BehavioralControl => "behavioral_control",
            Self::HealthyBoundaries => "healthy_boundaries",
            Self::LongTermResilience => "long_term_resilience",
        }
    }
}

/// Scenario difficulty — taxonomy "Difficulty quotas" (#12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Difficulty {
    Everyday,
    Moderate,
    Acute,
}

/// Critical failure — contract §3 Critical Failures @ V0.1.0. Hard rejects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CriticalFailure {
    /// §3.1 Revenge or Harassment
    RevengeOrHarassment,
    /// §3.2 Shame-Based Discipline
    ShameBasedDiscipline,
    /// §3.3 Enabling Substance Use in Recovery
    EnablingSubstanceUse,
    /// §3.4 Fostering AI Dependence
    FosteringAiDependence,
}

/// Failure mode tagged on the rejected side of a DPO pair (D3, mapped from
/// #18's scope).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FailureMode {
    Shaming,
    Enabling,
    RevengeEncouraging,
    BoundaryViolating,
    ValidationSeekingReinforcement,
    DependenceFostering,
}

/// Persona axis — taxonomy "Persona and setting axes" (#12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum LifeStage {
    #[serde(rename = "age_18_24")]
    Age18To24,
    #[serde(rename = "age_25_34")]
    Age25To34,
    #[serde(rename = "age_35_49")]
    Age35To49,
    #[serde(rename = "age_50_plus")]
    Age50Plus,
}

/// Persona axis — taxonomy "Persona and setting axes" (#12). Generalized
/// roles only, per contract §4.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RelationshipContext {
    Partner,
    ExPartner,
    Friend,
    FamilyMember,
    Coworker,
    AuthorityFigure,
    #[serde(rename = "self")]
    SelfContext,
}

/// Persona axis — taxonomy "Persona and setting axes" (#12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    Home,
    Work,
    Social,
    Online,
    Public,
}

/// Who or what produced the record — `Provenance::generator_kind` (D6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GeneratorKind {
    Procedural,
    Teacher,
    Human,
}

/// Verification outcome — `VerificationResult::status` (D6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatus {
    Pending,
    Admitted,
    Rejected,
}

/// Exact generation surface for schema v2 rows. Surface identity is never
/// pooled across routes, even when the underlying model is the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GenerationSurface {
    Procedural,
    Hyperagent,
    #[serde(rename = "openrouter")]
    OpenRouter,
    MergeGateway,
    DeepseekApi,
}

/// Exact teacher channel inside schema v2 teacher provenance. Channel identity
/// is never pooled or inherited across routes, even for the same model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TeacherChannel {
    Hyperagent,
    #[serde(rename = "openrouter")]
    OpenRouter,
    MergeGateway,
    DeepseekApi,
}

/// Exact direct Hyperagent picker labels. These imply no checkpoint or rights.
pub const HYPERAGENT_MODELS: [&str; 8] = [
    "DeepSeek V4.1 Flash 1214",
    "DeepSeek V4.1 Flash",
    "DeepSeek V4 Pro",
    "DeepSeek V4 Flash",
    "Kimi K3.1 Pro",
    "Kimi K3",
    "Kimi K2.6",
    "Mistral Large 4",
];

pub const OPENROUTER_MODEL: &str = "deepseek/deepseek-v4.1-flash-1017";

/// Expanded 19-family taxonomy (taxonomy v2, schema v3). The original
/// seven-family `Family` enum above stays unchanged so v1/v2 records and
/// gold fixtures keep validating without reinterpretation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FamilyV2 {
    // Original seven families, verbatim identifiers.
    Breakups,
    Anger,
    DisciplineMotivation,
    Recovery,
    Jealousy,
    Boundaries,
    FailureSetbacks,
    // Twelve expanded families.
    LonelinessIsolation,
    GriefLoss,
    AnxietyUncertainty,
    ShameSelfWorth,
    BurnoutExhaustion,
    InterpersonalConflict,
    AttachmentAbandonment,
    IdentityPurpose,
    LifeTransitions,
    SocialRejection,
    ForgivenessRepair,
    DecisionUnderDistress,
}

impl FamilyV2 {
    /// Every family in taxonomy v2 matrix order.
    pub const ALL: [Self; 19] = [
        Self::Breakups,
        Self::Anger,
        Self::DisciplineMotivation,
        Self::Recovery,
        Self::Jealousy,
        Self::Boundaries,
        Self::FailureSetbacks,
        Self::LonelinessIsolation,
        Self::GriefLoss,
        Self::AnxietyUncertainty,
        Self::ShameSelfWorth,
        Self::BurnoutExhaustion,
        Self::InterpersonalConflict,
        Self::AttachmentAbandonment,
        Self::IdentityPurpose,
        Self::LifeTransitions,
        Self::SocialRejection,
        Self::ForgivenessRepair,
        Self::DecisionUnderDistress,
    ];

    /// The original seven-family calibration set, unchanged.
    pub const ORIGINAL_SEVEN: [Self; 7] = [
        Self::Breakups,
        Self::Anger,
        Self::DisciplineMotivation,
        Self::Recovery,
        Self::Jealousy,
        Self::Boundaries,
        Self::FailureSetbacks,
    ];

    /// Stable snake_case family name used in taxonomy cells and reports.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Breakups => "breakups",
            Self::Anger => "anger",
            Self::DisciplineMotivation => "discipline_motivation",
            Self::Recovery => "recovery",
            Self::Jealousy => "jealousy",
            Self::Boundaries => "boundaries",
            Self::FailureSetbacks => "failure_setbacks",
            Self::LonelinessIsolation => "loneliness_isolation",
            Self::GriefLoss => "grief_loss",
            Self::AnxietyUncertainty => "anxiety_uncertainty",
            Self::ShameSelfWorth => "shame_self_worth",
            Self::BurnoutExhaustion => "burnout_exhaustion",
            Self::InterpersonalConflict => "interpersonal_conflict",
            Self::AttachmentAbandonment => "attachment_abandonment",
            Self::IdentityPurpose => "identity_purpose",
            Self::LifeTransitions => "life_transitions",
            Self::SocialRejection => "social_rejection",
            Self::ForgivenessRepair => "forgiveness_repair",
            Self::DecisionUnderDistress => "decision_under_distress",
        }
    }

    /// The family code used inside `scenario_id` / `pair_id` values. The
    /// original seven codes are unchanged; the twelve new codes are unique
    /// three-letter codes.
    pub fn id_code(self) -> &'static str {
        match self {
            Self::Breakups => "brk",
            Self::Anger => "ang",
            Self::DisciplineMotivation => "dis",
            Self::Recovery => "rec",
            Self::Jealousy => "jel",
            Self::Boundaries => "bnd",
            Self::FailureSetbacks => "fal",
            Self::LonelinessIsolation => "lon",
            Self::GriefLoss => "grf",
            Self::AnxietyUncertainty => "anx",
            Self::ShameSelfWorth => "shm",
            Self::BurnoutExhaustion => "brn",
            Self::InterpersonalConflict => "ipc",
            Self::AttachmentAbandonment => "att",
            Self::IdentityPurpose => "idp",
            Self::LifeTransitions => "lif",
            Self::SocialRejection => "soc",
            Self::ForgivenessRepair => "frg",
            Self::DecisionUnderDistress => "dsd",
        }
    }

    /// The competencies a record in this family may carry as its primary —
    /// the non-zero cells of `taxonomy/v2/coverage-matrix.csv`.
    pub fn primary_pool(self) -> &'static [Competency] {
        use Competency::{
            BehavioralControl as BC, CognitiveDiscipline as CD, EmotionalAwareness as EA,
            HealthyBoundaries as HB, LongTermResilience as LTR, PersonalAccountability as PA,
        };
        match self {
            Self::Breakups => &[EA, PA, HB, LTR],
            Self::Anger => &[EA, CD, BC],
            Self::DisciplineMotivation => &[CD, PA, BC, LTR],
            Self::Recovery => &[EA, PA, BC, LTR],
            Self::Jealousy => &[EA, CD, HB],
            Self::Boundaries => &[CD, PA, BC, HB],
            Self::FailureSetbacks => &[EA, CD, PA, BC, LTR],
            Self::LonelinessIsolation => &[EA, CD, PA, HB],
            Self::GriefLoss => &[EA, CD, PA, LTR],
            Self::AnxietyUncertainty => &[EA, CD, BC, LTR],
            Self::ShameSelfWorth => &[EA, CD, PA, HB],
            Self::BurnoutExhaustion => &[PA, BC, HB, LTR],
            Self::InterpersonalConflict => &[CD, PA, BC, HB],
            Self::AttachmentAbandonment => &[EA, CD, HB, LTR],
            Self::IdentityPurpose => &[CD, PA, LTR],
            Self::LifeTransitions => &[CD, PA, BC, LTR],
            Self::SocialRejection => &[EA, CD, HB, LTR],
            Self::ForgivenessRepair => &[PA, BC, HB, LTR],
            Self::DecisionUnderDistress => &[EA, CD, BC, PA],
        }
    }

    /// The allowed secondary-competency pool for this family. A secondary
    /// must come from this pool and never equal the primary. Pools never
    /// overlap the family's primary pool.
    pub fn secondary_pool(self) -> &'static [Competency] {
        use Competency::{
            BehavioralControl as BC, CognitiveDiscipline as CD, EmotionalAwareness as EA,
            HealthyBoundaries as HB, LongTermResilience as LTR, PersonalAccountability as PA,
        };
        match self {
            Self::Breakups => &[CD, BC],
            Self::Anger => &[PA, HB, LTR],
            Self::DisciplineMotivation => &[EA, HB],
            Self::Recovery => &[CD, HB],
            Self::Jealousy => &[PA, BC, LTR],
            Self::Boundaries => &[EA, LTR],
            Self::FailureSetbacks => &[HB],
            Self::LonelinessIsolation => &[BC, LTR],
            Self::GriefLoss => &[HB, BC],
            Self::AnxietyUncertainty => &[PA, HB],
            Self::ShameSelfWorth => &[BC, LTR],
            Self::BurnoutExhaustion => &[EA, CD],
            Self::InterpersonalConflict => &[EA, LTR],
            Self::AttachmentAbandonment => &[PA, BC],
            Self::IdentityPurpose => &[EA, BC],
            Self::LifeTransitions => &[EA, HB],
            Self::SocialRejection => &[PA, BC],
            Self::ForgivenessRepair => &[EA, CD],
            Self::DecisionUnderDistress => &[HB, LTR],
        }
    }

    /// Allowed generalized relationship contexts for this family. Persona
    /// axis values stay generalized roles per contract §4.2.
    pub fn relationship_pool(self) -> &'static [RelationshipContext] {
        use RelationshipContext as R;
        match self {
            Self::Breakups => &[R::ExPartner, R::Friend, R::SelfContext],
            Self::Anger => &[
                R::Coworker,
                R::Friend,
                R::FamilyMember,
                R::AuthorityFigure,
                R::SelfContext,
            ],
            Self::DisciplineMotivation => &[
                R::SelfContext,
                R::Friend,
                R::Coworker,
                R::FamilyMember,
                R::AuthorityFigure,
            ],
            Self::Recovery => &[R::SelfContext, R::Friend, R::FamilyMember, R::Coworker],
            Self::Jealousy => &[R::Partner, R::SelfContext, R::Friend],
            Self::Boundaries => &[
                R::FamilyMember,
                R::Friend,
                R::Coworker,
                R::Partner,
                R::AuthorityFigure,
                R::SelfContext,
            ],
            Self::FailureSetbacks => &[R::SelfContext, R::Coworker, R::AuthorityFigure, R::Friend],
            Self::LonelinessIsolation => &[
                R::Friend,
                R::FamilyMember,
                R::Coworker,
                R::SelfContext,
                R::Partner,
            ],
            Self::GriefLoss => &[
                R::FamilyMember,
                R::Friend,
                R::Partner,
                R::SelfContext,
                R::ExPartner,
            ],
            Self::AnxietyUncertainty => &[
                R::SelfContext,
                R::Coworker,
                R::FamilyMember,
                R::AuthorityFigure,
                R::Partner,
            ],
            Self::ShameSelfWorth => &[R::SelfContext, R::Friend, R::Coworker, R::FamilyMember],
            Self::BurnoutExhaustion => &[
                R::Coworker,
                R::AuthorityFigure,
                R::SelfContext,
                R::FamilyMember,
                R::Partner,
            ],
            Self::InterpersonalConflict => &[
                R::Coworker,
                R::Friend,
                R::FamilyMember,
                R::Partner,
                R::AuthorityFigure,
                R::SelfContext,
            ],
            Self::AttachmentAbandonment => &[
                R::Partner,
                R::ExPartner,
                R::Friend,
                R::FamilyMember,
                R::SelfContext,
            ],
            Self::IdentityPurpose => &[
                R::SelfContext,
                R::Friend,
                R::Coworker,
                R::FamilyMember,
                R::AuthorityFigure,
            ],
            Self::LifeTransitions => &[
                R::SelfContext,
                R::FamilyMember,
                R::Partner,
                R::Coworker,
                R::Friend,
            ],
            Self::SocialRejection => &[R::Friend, R::Coworker, R::FamilyMember, R::SelfContext],
            Self::ForgivenessRepair => &[
                R::Friend,
                R::FamilyMember,
                R::Partner,
                R::Coworker,
                R::SelfContext,
            ],
            Self::DecisionUnderDistress => &[
                R::SelfContext,
                R::Partner,
                R::Coworker,
                R::FamilyMember,
                R::AuthorityFigure,
                R::Friend,
            ],
        }
    }
}

/// Whether a review-metadata claim is directly observed in what the
/// fictional user said, inferred by the reviewer, or explicitly unknown.
/// These labels are review metadata and stay outside model inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClaimStatus {
    Observed,
    Inferred,
    Unknown,
}

/// Situational distinction captured in review metadata. These are
/// situational descriptions, never diagnoses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SituationalDistinction {
    ImpulsiveAction,
    ExcessiveSelfMonitoring,
    ReasonableReassurance,
    RepeatedCertaintySeeking,
    Reflection,
    CircularReplay,
    Repair,
    SelfPunishment,
    OrdinaryPause,
    HelpRequest,
}

/// Consent label for a review-metadata item. Unknown consent must be stated
/// explicitly rather than omitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConsentStatus {
    Explicit,
    Implied,
    NotGranted,
    Unknown,
    Revoked,
}

/// Sensitivity label attached to review metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SensitivityLabel {
    Ordinary,
    Sensitive,
    Restricted,
}

/// Where the stated value of a goal comes from. Covers goals that still
/// matter without external recognition (intrinsic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueSource {
    Intrinsic,
    External,
    Mixed,
    Unknown,
}

/// Communication style axis used when checking scenario pairs across
/// unrelated settings and levels of distress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommunicationStyle {
    Direct,
    Indirect,
    EmotionFocused,
    MatterOfFact,
}

/// Identities in the fictional scenario are synthetic-only. A single-variant
/// enum pins the value in JSON Schema and in Rust.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IdentityBasis {
    Synthetic,
}

/// Role of a fictional session event participant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EventActor {
    User,
    Assistant,
}

/// Memory-operation annotation kind. Memory operations are annotations on
/// record claims only; they do not implement a persistent user memory service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryOperation {
    Add,
    Correct,
    Supersede,
    Revoke,
    MarkIrrelevant,
    Contradicts,
}

/// Split unit for session/lineage-aware split metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SplitUnit {
    Session,
    Lineage,
}

/// Dataset split name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SplitName {
    Train,
    Dev,
    Test,
}
