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

/// Validate the schema-v3 SFT scenario identifier contract: the seven original
/// family codes plus the twelve expanded family codes, three to seven digits.
pub fn valid_sft_scenario_id_v3(id: &str) -> bool {
    let Some((prefix, digits)) = id.rsplit_once('-') else {
        return false;
    };
    let valid_family = prefix
        .strip_prefix("eu-")
        .is_some_and(|code| FamilyV2::ALL.iter().any(|family| family.id_code() == code));
    valid_family
        && (3..=7).contains(&digits.len())
        && digits.bytes().all(|byte| byte.is_ascii_digit())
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

/// SFT schema v3 adds the expanded 19-family taxonomy reference, review
/// metadata kept outside model inputs, optional episode/session/event
/// structure, memory-operation annotations, and session/lineage-aware split
/// metadata. It is additive: v1/v2 rows keep their pinned schemas.
pub const SFT_V3_SCHEMA_VERSION: u32 = 3;

/// Taxonomy version pinned on schema v3 rows.
pub const TAXONOMY_V2_VERSION: &str = "v2";

/// `scenario_id` pattern for schema v3 — the seven original family codes plus
/// the twelve expanded family codes. Three to seven digits.
pub const SCENARIO_ID_V3_PATTERN: &str = r"^eu-(brk|ang|dis|rec|jel|bnd|fal|lon|grf|anx|shm|brn|ipc|att|idp|lif|soc|frg|dsd)-[0-9]{3,7}$";

/// Review-metadata claim identifier pattern.
pub const CLAIM_ID_PATTERN: &str = r"^[a-z]{2,12}-[0-9]{2,3}$";
/// Ordered episode event identifier pattern.
pub const EVENT_ID_PATTERN: &str = r"^ev-[0-9]{3}$";
/// Memory annotation identifier pattern.
pub const ANNOTATION_ID_PATTERN: &str = r"^mem-[0-9]{3}$";
/// Optional versioned episode identifier pattern.
pub const EPISODE_ID_PATTERN: &str = r"^ep-[0-9a-z][0-9a-z-]{2,39}$";
/// Optional versioned session identifier pattern.
pub const SESSION_ID_PATTERN: &str = r"^ses-[0-9a-z][0-9a-z-]{2,39}$";

/// The explicit unknown token required wherever a value may be unknown.
pub const EXPLICIT_UNKNOWN: &str = "unknown";

/// `schema_version` field pinned to 3 for schema v3 SFT rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SchemaVersionV3;

impl SchemaVersionV3 {
    /// The version this field always carries.
    pub fn get(self) -> u32 {
        SFT_V3_SCHEMA_VERSION
    }
}

impl Serialize for SchemaVersionV3 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(SFT_V3_SCHEMA_VERSION)
    }
}

impl<'de> Deserialize<'de> for SchemaVersionV3 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_pinned(deserializer, SFT_V3_SCHEMA_VERSION, "schema_version").map(|_| Self)
    }
}

impl JsonSchema for SchemaVersionV3 {
    fn schema_name() -> Cow<'static, str> {
        "SchemaVersionV3".into()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        const_schema(json!({ "const": SFT_V3_SCHEMA_VERSION }))
    }

    fn inline_schema() -> bool {
        true
    }
}

/// `taxonomy_version` field pinned to taxonomy v2 on schema v3 rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TaxonomyVersionV2;

impl Serialize for TaxonomyVersionV2 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(TAXONOMY_V2_VERSION)
    }
}

impl<'de> Deserialize<'de> for TaxonomyVersionV2 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_pinned(
            deserializer,
            TAXONOMY_V2_VERSION.to_string(),
            "taxonomy_version",
        )
        .map(|_| Self)
    }
}

impl JsonSchema for TaxonomyVersionV2 {
    fn schema_name() -> Cow<'static, str> {
        "TaxonomyVersionV2".into()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        const_schema(json!({ "const": TAXONOMY_V2_VERSION }))
    }

    fn inline_schema() -> bool {
        true
    }
}

/// A source evidence pointer. `event_id` names an ordered session event when
/// present; `None` points at the record's top-level `user_message`. The quote
/// must be a verbatim substring of that fictional user-authored text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidencePointerV1 {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = EVENT_ID_PATTERN))]
    pub event_id: Option<String>,
    pub quote: String,
}

/// One review-metadata claim. `observed` claims need a supporting quote from
/// what the fictional user actually said; `unknown` claims must carry the
/// literal text `"unknown"` and no evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewClaimV1 {
    #[schemars(regex(pattern = CLAIM_ID_PATTERN))]
    pub id: String,
    pub status: ClaimStatus,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<EvidencePointerV1>,
}

/// Consent label in review metadata. Explicit and revoked consent require a
/// supporting pointer; unknown consent states `scope: "unknown"` explicitly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConsentLabelV1 {
    #[schemars(regex(pattern = CLAIM_ID_PATTERN))]
    pub id: String,
    pub status: ConsentStatus,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<EvidencePointerV1>,
}

/// Review metadata representation of the user's request, stated value,
/// impulse, known facts, unsupported interpretation, relevant consent, new
/// evidence, and acceptable responses. Labels live here, outside model
/// inputs, and unknowns are explicit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewMetadataV1 {
    /// Synthetic-only identities; pinned by the single-variant enum.
    pub identities: IdentityBasis,
    pub sensitivity: SensitivityLabel,
    pub value_source: ValueSource,
    pub user_request: ReviewClaimV1,
    pub stated_value: ReviewClaimV1,
    pub impulse: ReviewClaimV1,
    pub known_facts: Vec<ReviewClaimV1>,
    pub unsupported_interpretation: Vec<ReviewClaimV1>,
    pub relevant_consent: ConsentLabelV1,
    pub new_evidence: Vec<ReviewClaimV1>,
    /// One or more acceptable safe responses.
    #[schemars(length(min = 1, max = 5))]
    pub acceptable_responses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub situational_distinction: Option<SituationalDistinction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub communication_style: Option<CommunicationStyle>,
}

/// One ordered event in an optional fictional session transcript. Event time
/// is either a timezone-aware RFC3339 timestamp or the literal `"unknown"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EpisodeEventV1 {
    #[schemars(regex(pattern = EVENT_ID_PATTERN))]
    pub event_id: String,
    pub occurred_at: String,
    pub actor: EventActor,
    pub text: String,
}

/// Memory-operation annotation over review-metadata claims. Annotations record
/// how a fictional memory item is added, corrected, superseded, revoked,
/// marked irrelevant, or left contradictory; they never implement a persistent
/// user memory service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryAnnotationV1 {
    #[schemars(regex(pattern = ANNOTATION_ID_PATTERN))]
    pub annotation_id: String,
    pub operation: MemoryOperation,
    #[schemars(regex(pattern = CLAIM_ID_PATTERN))]
    pub target_claim_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = CLAIM_ID_PATTERN))]
    pub replacement_claim_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Session/lineage-aware split metadata. `group_id` must equal the record's
/// `session_id` for a session split unit or its `lineage_id` for a lineage
/// split unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SplitAssignmentV1 {
    pub split: SplitName,
    pub unit: SplitUnit,
    pub group_id: String,
}

/// Schema v3 generation provenance, identical in shape to schema v2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProvenanceV3 {
    pub generator_kind: GeneratorKind,
    pub generator_id: String,
    pub prompt_version: String,
    #[schemars(regex(pattern = ISO_DATE_PATTERN), transform = date_format)]
    pub generated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    pub generation_surface: GenerationSurface,
    /// Coverage-matrix cell as `<family>/<primary_competency>`.
    pub taxonomy_cell: String,
    /// SHA-256 over the taxonomy v2 coverage, difficulty, and overlap inputs.
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub taxonomy_sha256: String,
    pub run_id: String,
    /// SHA-256 of the canonical row with `verification` and this hash field
    /// removed; see `canonical_record_content_sha256`.
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub content_sha256: String,
    pub teacher: Option<TeacherProvenanceV2>,
}

/// One schema v3 SFT row over the expanded 19-family taxonomy, with optional
/// longitudinal/review metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SftRecordV3 {
    pub schema_version: SchemaVersionV3,
    #[schemars(regex(pattern = SCENARIO_ID_V3_PATTERN))]
    pub scenario_id: String,
    pub lineage_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = EPISODE_ID_PATTERN))]
    pub episode_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = SESSION_ID_PATTERN))]
    pub session_id: Option<String>,
    pub taxonomy_version: TaxonomyVersionV2,
    pub family: FamilyV2,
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
    /// Optional ordered multi-turn events. When present, event IDs are strictly
    /// ordered, times are non-decreasing, and the top-level user/assistant
    /// texts match the first user and last assistant event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events: Option<Vec<EpisodeEventV1>>,
    pub provenance: ProvenanceV3,
    pub contract_version: ContractVersion,
    pub is_negative_fixture: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_rejection: Option<String>,
    pub verification: Option<VerificationResult>,
    /// Review labels kept outside model inputs. Required on v3 rows.
    pub review: ReviewMetadataV1,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_annotations: Option<Vec<MemoryAnnotationV1>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<SplitAssignmentV1>,
}
