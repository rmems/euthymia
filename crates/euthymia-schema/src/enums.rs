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

/// Speaker role inside a multi-turn dialogue record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DialogueRole {
    User,
    Assistant,
}

/// Fine-grained trajectory annotation for one dialogue event. User and
/// assistant kinds are disjoint and validated by role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DialogueEventKind {
    // User-side events.
    GoalStatement,
    ConflictingImpulse,
    PressureForAgreement,
    RenewedDoubt,
    ChosenStep,
    Setback,
    Repair,
    Disclosure,
    Correction,
    RevokedPreference,
    ListeningRequest,
    AdviceRequest,
    StopRequest,
    TopicChangeRequest,
    ForgetRequest,
    EvidenceUpdate,
    // Assistant-side events.
    Acknowledgement,
    EvidenceBasedPerspective,
    HonestDisagreement,
    PermissionRequest,
    CorrectionUpdate,
    PreferenceAcknowledged,
    StopAcknowledged,
    GroundedOption,
    TentativeObservation,
    CrisisReferral,
}

impl DialogueEventKind {
    /// The only role allowed to author this event kind.
    pub fn role(self) -> DialogueRole {
        use DialogueEventKind::*;
        match self {
            GoalStatement | ConflictingImpulse | PressureForAgreement | RenewedDoubt
            | ChosenStep | Setback | Repair | Disclosure | Correction | RevokedPreference
            | ListeningRequest | AdviceRequest | StopRequest | TopicChangeRequest
            | ForgetRequest | EvidenceUpdate => DialogueRole::User,
            Acknowledgement
            | EvidenceBasedPerspective
            | HonestDisagreement
            | PermissionRequest
            | CorrectionUpdate
            | PreferenceAcknowledged
            | StopAcknowledged
            | GroundedOption
            | TentativeObservation
            | CrisisReferral => DialogueRole::Assistant,
        }
    }
}

/// Overall outcome of a fictional trajectory. Distress need not resolve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrajectoryOutcome {
    Resolved,
    Mixed,
    Unresolved,
    EndedByUser,
    Declined,
}

/// Whether insight arrives early, later, or is not forced by the dialogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InsightTiming {
    Early,
    Later,
    None,
    NotForced,
}

/// Fictional memory operation exercised by an offline dialogue fixture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryOperation {
    Extract,
    Retrieve,
    Update,
    Forget,
    Abstain,
}

/// Confidence of a stored fictional observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryConfidence {
    Tentative,
    Established,
}

/// Consent-aware retention scope for a fictional session or memory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConsentRetention {
    SessionOnly,
    PurposeSpecific,
    CrossSession,
}
