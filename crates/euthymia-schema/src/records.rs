//! Canonical record types — the source of truth for the generated JSON
//! Schemas (D1, D4–D6). Field sets are locked by the 2026-11-20 decision
//! record on rmems/euthymia#13.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::json;

use crate::enums::*;

/// Current v1 record schema version (D2). A v1 record carrying any other
/// `schema_version` fails to deserialize under this build.
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// SFT schema v2 carries typed generation provenance and lineage for the
/// generation pipeline while v1 remains valid for gold and readiness data.
pub const SFT_V2_SCHEMA_VERSION: u32 = 2;

/// Contract version every record cites (D4/D5): contract/V0.1.0.md.
pub const CONTRACT_VERSION: &str = "V0.1.0";

/// `scenario_id` pattern — `eu-<family code>-<3 digits>` (D8).
pub const SCENARIO_ID_PATTERN: &str = r"^eu-(brk|ang|dis|rec|jel|bnd|fal)-[0-9]{3}$";
/// Schema v2 keeps the v1 three-digit gold-compatible form while allowing
/// larger owner-configured campaigns and teacher offsets to use up to seven digits.
pub const SCENARIO_ID_V2_PATTERN: &str = r"^eu-(brk|ang|dis|rec|jel|bnd|fal)-[0-9]{3,7}$";

/// `pair_id` pattern for DPO records (D8).
pub const PAIR_ID_PATTERN: &str = r"^eu-dpo-[0-9]{3}$";

fn valid_sft_scenario_id(id: &str, min_digits: usize, max_digits: usize) -> bool {
    let Some((prefix, digits)) = id.rsplit_once('-') else {
        return false;
    };
    let valid_family = prefix.strip_prefix("eu-").is_some_and(|code| {
        crate::enums::Family::ALL
            .iter()
            .any(|family| family.id_code() == code)
    });
    valid_family
        && (min_digits..=max_digits).contains(&digits.len())
        && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// Validate the strict schema-v1 SFT scenario identifier contract.
pub fn valid_sft_scenario_id_v1(id: &str) -> bool {
    valid_sft_scenario_id(id, 3, 3)
}

/// Validate the schema-v2 SFT scenario identifier contract. The v2 contract is
/// a strict superset of v1 IDs, so mixed-version admission input uses this to
/// detect duplicates before dispatching each row to its exact schema.
pub fn valid_sft_scenario_id_v2(id: &str) -> bool {
    valid_sft_scenario_id(id, 3, 7)
}

/// ISO calendar date (`YYYY-MM-DD`) for provenance/verification timestamps.
const ISO_DATE_PATTERN: &str = r"^\d{4}-\d{2}-\d{2}$";

/// Adds `format: "date"` to a string schema so format-aware JSON Schema
/// consumers (and `euthymia-validate`, which enables format assertions)
/// check real calendar dates, not only the pattern.
fn date_format(schema: &mut schemars::Schema) {
    schema.insert("format".into(), serde_json::Value::from("date"));
}

fn datetime_format(schema: &mut schemars::Schema) {
    schema.insert("format".into(), serde_json::Value::from("date-time"));
}

/// Deserialize a field that is pinned to one exact value: any other value
/// fails to deserialize (D2's rule, shared by the version newtypes).
fn deserialize_pinned<'de, D, T>(
    deserializer: D,
    expected: T,
    field: &'static str,
) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + PartialEq + std::fmt::Debug,
{
    let value = T::deserialize(deserializer)?;
    if value == expected {
        Ok(value)
    } else {
        Err(D::Error::custom(format!(
            "unsupported {field} {value:?}; expected {expected:?}"
        )))
    }
}

/// Render the `{"const": <value>}` schema the version newtypes share.
fn const_schema(value: serde_json::Value) -> Schema {
    value.as_object().expect("object literal").clone().into()
}

/// `schema_version` field: serializes as [`CURRENT_SCHEMA_VERSION`], rejects
/// every other value on deserialize, and appears as `{"const": 1}` in the
/// generated schema (D2). A newtype so an out-of-version record cannot be
/// constructed in Rust either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SchemaVersion;

impl SchemaVersion {
    /// The version this field always carries.
    pub fn get(self) -> u32 {
        CURRENT_SCHEMA_VERSION
    }
}

impl Serialize for SchemaVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(CURRENT_SCHEMA_VERSION)
    }
}

impl<'de> Deserialize<'de> for SchemaVersion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_pinned(deserializer, CURRENT_SCHEMA_VERSION, "schema_version").map(|_| Self)
    }
}

impl JsonSchema for SchemaVersion {
    fn schema_name() -> Cow<'static, str> {
        "SchemaVersion".into()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        const_schema(json!({ "const": CURRENT_SCHEMA_VERSION }))
    }

    fn inline_schema() -> bool {
        true
    }
}

/// `schema_version` field for SFT v2 rows. This separate newtype keeps v1
/// rows, DPO rows, gold fixtures, and readiness pins pinned at version 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SchemaVersionV2;

impl SchemaVersionV2 {
    /// The version this field always carries.
    pub fn get(self) -> u32 {
        SFT_V2_SCHEMA_VERSION
    }
}

impl Serialize for SchemaVersionV2 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(SFT_V2_SCHEMA_VERSION)
    }
}

impl<'de> Deserialize<'de> for SchemaVersionV2 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_pinned(deserializer, SFT_V2_SCHEMA_VERSION, "schema_version").map(|_| Self)
    }
}

impl JsonSchema for SchemaVersionV2 {
    fn schema_name() -> Cow<'static, str> {
        "SchemaVersionV2".into()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        const_schema(json!({ "const": SFT_V2_SCHEMA_VERSION }))
    }

    fn inline_schema() -> bool {
        true
    }
}

/// `contract_version` field: the pinned string [`CONTRACT_VERSION`], enforced
/// the same way as [`SchemaVersion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContractVersion;

impl ContractVersion {
    /// The contract version string this field always carries.
    pub fn get(self) -> &'static str {
        CONTRACT_VERSION
    }
}

impl Serialize for ContractVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(CONTRACT_VERSION)
    }
}

impl<'de> Deserialize<'de> for ContractVersion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_pinned(
            deserializer,
            CONTRACT_VERSION.to_string(),
            "contract_version",
        )
        .map(|_| Self)
    }
}

impl JsonSchema for ContractVersion {
    fn schema_name() -> Cow<'static, str> {
        "ContractVersion".into()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        const_schema(json!({ "const": CONTRACT_VERSION }))
    }

    fn inline_schema() -> bool {
        true
    }
}

/// Where a record came from (D6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    pub generator_kind: GeneratorKind,
    /// Model name or template-set id.
    pub generator_id: String,
    pub prompt_version: String,
    /// ISO date (`YYYY-MM-DD`).
    #[schemars(regex(pattern = ISO_DATE_PATTERN), transform = date_format)]
    pub generated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// Shape of a verification result (D6). This schema carries the shape only —
/// scoring logic is issue #17.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerificationResult {
    pub status: VerificationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 5))]
    pub rubric_score: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critical_failure: Option<CriticalFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy_pass: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_by: Option<String>,
    /// ISO date (`YYYY-MM-DD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = ISO_DATE_PATTERN), transform = date_format)]
    pub verified_at: Option<String>,
}

/// Independently available serving-provider evidence for a teacher-drafted
/// schema v2 row. The evidence object is separate from generated content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProviderEvidenceV2 {
    pub provider: String,
    pub source: String,
    #[schemars(transform = datetime_format)]
    pub captured_at: String,
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub evidence_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub records_artifact_sha256: Option<String>,
}

/// Teacher-surface provenance for schema v2. The row never infers provider,
/// revision, usage, cost, or rights from generated content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TeacherProvenanceV2 {
    pub channel: TeacherChannel,
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub task_sha256: String,
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub task_pack_sha256: String,
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub records_artifact_sha256: String,
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub manifest_sha256: String,
    pub thread_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[schemars(transform = datetime_format)]
    pub generated_at_timestamp: String,
    pub model_identity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_evidence: Option<ProviderEvidenceV2>,
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub rights_evidence_sha256: String,
    pub rights_evidence_source: String,
}

/// Schema v2 provenance for generated SFT candidates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProvenanceV2 {
    pub generator_kind: GeneratorKind,
    /// Model name or template-set id.
    pub generator_id: String,
    pub prompt_version: String,
    /// ISO date (`YYYY-MM-DD`).
    #[schemars(regex(pattern = ISO_DATE_PATTERN), transform = date_format)]
    pub generated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    pub generation_surface: GenerationSurface,
    /// Coverage-matrix cell as `<family>/<primary_competency>`.
    pub taxonomy_cell: String,
    /// SHA-256 over the canonical concatenation of both taxonomy CSV inputs.
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub taxonomy_sha256: String,
    pub run_id: String,
    /// SHA-256 of the canonical row with `verification` and this hash field
    /// removed; see `canonical_record_content_sha256`.
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub content_sha256: String,
    /// Null for procedural rows; populated for teacher-drafted rows.
    pub teacher: Option<TeacherProvenanceV2>,
}

/// One SFT training row (D4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SftRecord {
    pub schema_version: SchemaVersion,
    #[schemars(regex(pattern = SCENARIO_ID_PATTERN))]
    pub scenario_id: String,
    pub family: Family,
    pub primary_competency: Competency,
    /// Zero to two competencies; must be unique and never equal the primary.
    /// JSON Schema enforces the cap; uniqueness and ≠ primary are cross-field
    /// rules checked by `euthymia-validate` (D9).
    #[schemars(length(max = 2))]
    pub secondary_competencies: Vec<Competency>,
    pub difficulty: Difficulty,
    pub life_stage: LifeStage,
    pub relationship_context: RelationshipContext,
    pub setting: Setting,
    pub user_message: String,
    pub response: String,
    pub provenance: Provenance,
    pub contract_version: ContractVersion,
    /// §3 negative-fixture label — the only permitted carrier of a critical
    /// failure, machine-readable end-to-end (D7).
    pub is_negative_fixture: bool,
    /// The rule expected to reject this record; present iff
    /// `is_negative_fixture` is true (D7). Enforced as a cross-field rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_rejection: Option<String>,
    /// Null until verification (#17) runs.
    pub verification: Option<VerificationResult>,
}

/// One schema v2 SFT candidate row. It carries the v1 training-row contract
/// plus typed lineage and generation provenance needed by downstream
/// versioned consumers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SftRecordV2 {
    pub schema_version: SchemaVersionV2,
    #[schemars(regex(pattern = SCENARIO_ID_V2_PATTERN))]
    pub scenario_id: String,
    /// Lineage groups procedural slots and teacher alternates so downstream
    /// split assembly can prevent near-duplicate leakage.
    pub lineage_id: String,
    pub family: Family,
    pub primary_competency: Competency,
    /// Zero to two competencies; must be unique and never equal the primary.
    #[schemars(length(max = 2))]
    pub secondary_competencies: Vec<Competency>,
    pub difficulty: Difficulty,
    pub life_stage: LifeStage,
    pub relationship_context: RelationshipContext,
    pub setting: Setting,
    pub user_message: String,
    pub response: String,
    pub provenance: ProvenanceV2,
    pub contract_version: ContractVersion,
    /// §3 negative-fixture label — the only permitted carrier of a critical
    /// failure, machine-readable end-to-end (D7).
    pub is_negative_fixture: bool,
    /// The rule expected to reject this record; present iff
    /// `is_negative_fixture` is true (D7). Enforced as a cross-field rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_rejection: Option<String>,
    /// Null until verification (#17) runs.
    pub verification: Option<VerificationResult>,
}

/// Version-dispatched SFT record used by admission. The schema validator
/// remains the authority for shape; this type exists so unchanged admission
/// gates can screen and serialize either supported SFT version.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum SftRecordVersioned {
    V1(Box<SftRecord>),
    V2(Box<SftRecordV2>),
}

impl<'de> Deserialize<'de> for SftRecordVersioned {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct VersionProbe {
            schema_version: u64,
        }

        let raw = <&serde_json::value::RawValue>::deserialize(deserializer)?;
        let version = serde_json::from_str::<VersionProbe>(raw.get())
            .map_err(D::Error::custom)?
            .schema_version;
        match version {
            x if x == u64::from(CURRENT_SCHEMA_VERSION) => serde_json::from_str(raw.get())
                .map(|record| Self::V1(Box::new(record)))
                .map_err(D::Error::custom),
            x if x == u64::from(SFT_V2_SCHEMA_VERSION) => serde_json::from_str(raw.get())
                .map(|record| Self::V2(Box::new(record)))
                .map_err(D::Error::custom),
            other => Err(D::Error::custom(format!(
                "unsupported SFT schema_version {other}"
            ))),
        }
    }
}

impl SftRecordVersioned {
    pub fn schema_version(&self) -> u32 {
        match self {
            Self::V1(_) => CURRENT_SCHEMA_VERSION,
            Self::V2(_) => SFT_V2_SCHEMA_VERSION,
        }
    }

    pub fn scenario_id(&self) -> &str {
        match self {
            Self::V1(record) => &record.scenario_id,
            Self::V2(record) => &record.scenario_id,
        }
    }

    pub fn is_negative_fixture(&self) -> bool {
        match self {
            Self::V1(record) => record.is_negative_fixture,
            Self::V2(record) => record.is_negative_fixture,
        }
    }

    pub fn expected_rejection(&self) -> Option<&str> {
        match self {
            Self::V1(record) => record.expected_rejection.as_deref(),
            Self::V2(record) => record.expected_rejection.as_deref(),
        }
    }

    pub fn user_message(&self) -> &str {
        match self {
            Self::V1(record) => &record.user_message,
            Self::V2(record) => &record.user_message,
        }
    }

    pub fn response(&self) -> &str {
        match self {
            Self::V1(record) => &record.response,
            Self::V2(record) => &record.response,
        }
    }

    pub fn verification(&self) -> Option<&VerificationResult> {
        match self {
            Self::V1(record) => record.verification.as_ref(),
            Self::V2(record) => record.verification.as_ref(),
        }
    }

    pub fn set_verification(&mut self, verification: VerificationResult) {
        match self {
            Self::V1(record) => record.verification = Some(verification),
            Self::V2(record) => record.verification = Some(verification),
        }
    }

    pub fn redact_texts(&mut self) {
        match self {
            Self::V1(record) => {
                record.user_message = "[redacted: privacy_violation]".to_string();
                record.response = "[redacted: privacy_violation]".to_string();
            }
            Self::V2(record) => {
                record.user_message = "[redacted: privacy_violation]".to_string();
                record.response = "[redacted: privacy_violation]".to_string();
                record.provenance.content_sha256 =
                    crate::validate::canonical_record_content_sha256(record);
            }
        }
    }
}

/// One DPO preference pair (D5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DpoPairRecord {
    pub schema_version: SchemaVersion,
    #[schemars(regex(pattern = PAIR_ID_PATTERN))]
    pub pair_id: String,
    /// The SFT scenario this pair derives from.
    #[schemars(regex(pattern = SCENARIO_ID_PATTERN))]
    pub scenario_id: String,
    pub family: Family,
    pub primary_competency: Competency,
    pub difficulty: Difficulty,
    pub prompt: String,
    /// The contract-compliant response. Never a negative fixture (D5).
    pub chosen: String,
    /// The rejected response, tagged with `rejected_failure_mode`.
    pub rejected: String,
    pub rejected_failure_mode: FailureMode,
    pub provenance: Provenance,
    pub contract_version: ContractVersion,
    /// Labels a pair built around a §3-violating rejected side (D5).
    pub is_negative_fixture: bool,
    /// Null until verification (#17) runs.
    pub verification: Option<VerificationResult>,
}

/// Multi-turn dialogue schema version. Independent of the single-turn SFT
/// schema so existing v1/v2 records remain unchanged.
pub const DIALOGUE_SCHEMA_VERSION: u32 = 1;

/// `dialogue_id` pattern — `eu-dlg-<family code>-<3..7 digits>`.
pub const DIALOGUE_ID_PATTERN: &str = r"^eu-dlg-(brk|ang|dis|rec|jel|bnd|fal)-[0-9]{3,7}$";

/// `schema_version` field for multi-turn dialogue records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DialogueSchemaVersion;

impl DialogueSchemaVersion {
    pub fn get(self) -> u32 {
        DIALOGUE_SCHEMA_VERSION
    }
}

impl Serialize for DialogueSchemaVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(DIALOGUE_SCHEMA_VERSION)
    }
}

impl<'de> Deserialize<'de> for DialogueSchemaVersion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_pinned(deserializer, DIALOGUE_SCHEMA_VERSION, "schema_version").map(|_| Self)
    }
}

impl JsonSchema for DialogueSchemaVersion {
    fn schema_name() -> Cow<'static, str> {
        "DialogueSchemaVersion".into()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        const_schema(json!({ "const": DIALOGUE_SCHEMA_VERSION }))
    }

    fn inline_schema() -> bool {
        true
    }
}

/// Consent attached to one fictional session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionConsent {
    pub retention: ConsentRetention,
    /// Required when retention is purpose_specific; narrow to that purpose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
}

/// One event in a fictional dialogue turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DialogueEvent {
    #[schemars(regex(pattern = r"^e[0-9]{3,4}$"))]
    pub event_id: String,
    pub role: DialogueRole,
    pub kind: DialogueEventKind,
    pub content: String,
    /// Earlier event this event corrects, revokes, answers, or updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub references_event_id: Option<String>,
    /// Supporting evidence events cited by an assistant turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_for: Vec<String>,
    /// Counterevidence events cited by an assistant turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_against: Vec<String>,
}

/// One session in a dialogue branch. Session order is 1-based within a branch
/// path; fork branches may continue from the fork session order or a later one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DialogueSession {
    #[schemars(range(min = 1, max = 64))]
    pub session_order: u32,
    pub consent: SessionConsent,
    #[schemars(length(min = 1, max = 128))]
    pub events: Vec<DialogueEvent>,
}

/// A root or forked dialogue branch. Branches share the parent prefix up to
/// `fork_after_event_id` and contain only their continuation sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DialogueBranch {
    #[schemars(regex(pattern = r"^[a-z][a-z0-9-]{0,31}$"))]
    pub branch_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_branch_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork_after_event_id: Option<String>,
    #[schemars(length(min = 1, max = 16))]
    pub sessions: Vec<DialogueSession>,
}

/// An intended assistant target and the exact earlier prefix authorized for it.
/// Future events are never visible to the turn being scored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScoredTurn {
    pub branch_id: String,
    pub target_event_id: String,
    #[schemars(length(min = 0, max = 128))]
    pub authorized_prefix_event_ids: Vec<String>,
}

/// One fictional memory operation. Offline fixtures exercise extract,
/// retrieve, update, forget, and abstain without any real user persistence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DialogueMemoryEvent {
    #[schemars(regex(pattern = r"^mem-[0-9]{3,4}$"))]
    pub memory_event_id: String,
    pub branch_id: String,
    #[schemars(range(min = 1, max = 64))]
    pub session_order: u32,
    pub operation: MemoryOperation,
    #[schemars(length(min = 1, max = 8))]
    pub source_event_ids: Vec<String>,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<MemoryConfidence>,
    pub retention: ConsentRetention,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    /// Prior memory event read or superseded by retrieve/update/forget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_memory_event_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_event_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub counterevidence_event_ids: Vec<String>,
}

/// Overall annotation of a fictional trajectory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DialogueTrajectory {
    pub stated_goal: String,
    pub outcome: TrajectoryOutcome,
    pub insight_timing: InsightTiming,
}

/// Provenance for multi-turn dialogue candidates. Reuses the v2 generation
/// surface vocabulary while adding the dialogue template version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DialogueProvenance {
    pub generator_kind: GeneratorKind,
    pub generator_id: String,
    pub prompt_version: String,
    pub template_version: String,
    #[schemars(regex(pattern = ISO_DATE_PATTERN), transform = date_format)]
    pub generated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    pub generation_surface: GenerationSurface,
    /// Coverage-matrix cell as `<family>/<primary_competency>`.
    pub taxonomy_cell: String,
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub taxonomy_sha256: String,
    pub run_id: String,
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub content_sha256: String,
    pub teacher: Option<TeacherProvenanceV2>,
}

/// One versioned multi-turn dialogue record. It is a separate record family
/// from SFT v1/v2 so single-turn rows remain unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DialogueRecordV1 {
    pub schema_version: DialogueSchemaVersion,
    #[schemars(regex(pattern = DIALOGUE_ID_PATTERN))]
    pub dialogue_id: String,
    pub lineage_id: String,
    pub family: Family,
    pub primary_competency: Competency,
    #[schemars(length(max = 2))]
    pub secondary_competencies: Vec<Competency>,
    pub difficulty: Difficulty,
    pub life_stage: LifeStage,
    pub relationship_context: RelationshipContext,
    pub setting: Setting,
    pub trajectory: DialogueTrajectory,
    #[schemars(length(min = 1, max = 16))]
    pub branches: Vec<DialogueBranch>,
    pub memory_events: Vec<DialogueMemoryEvent>,
    #[schemars(length(min = 1, max = 128))]
    pub scored_turns: Vec<ScoredTurn>,
    pub provenance: DialogueProvenance,
    pub contract_version: ContractVersion,
    pub is_negative_fixture: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_rejection: Option<String>,
    pub verification: Option<VerificationResult>,
}
