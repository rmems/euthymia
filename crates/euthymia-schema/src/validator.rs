//! Reusable record-validation engine shared by `euthymia-validate` and the
//! admission pipeline. SFT lines dispatch explicitly by `schema_version` so
//! v1 gold/readiness rows and v2 generated candidates use the same interface
//! without weakening either version's pinned shape.

use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::dialogue::dialogue_cross_field_errors;
use crate::records::{CURRENT_SCHEMA_VERSION, SFT_V2_SCHEMA_VERSION};
use crate::schema::{DIALOGUE_SCHEMA_FILE, DPO_SCHEMA_FILE, SFT_SCHEMA_FILE, SFT_V2_SCHEMA_FILE};
use crate::validate::{dpo_cross_field_errors, sft_cross_field_errors, sft_v2_cross_field_errors};

/// Which record schema family to validate against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum RecordKind {
    /// SFT records (`schemas/sft_record.v1.json` and `schemas/sft_record.v2.json`)
    Sft,
    /// DPO preference pairs (`schemas/dpo_pair.v1.json`)
    Dpo,
    /// Multi-turn dialogue records (`schemas/dialogue_record.v1.json`)
    Dialogue,
}

impl RecordKind {
    /// The key uniquely identifying one record of this kind.
    pub fn id_key(self) -> &'static str {
        match self {
            Self::Sft => "scenario_id",
            Self::Dpo => "pair_id",
            Self::Dialogue => "dialogue_id",
        }
    }
}

enum CompiledSchema {
    Sft {
        v1: jsonschema::Validator,
        v2: jsonschema::Validator,
    },
    Dpo(jsonschema::Validator),
    Dialogue(jsonschema::Validator),
}

/// A compiled validator for one record kind.
pub struct RecordValidator {
    kind: RecordKind,
    schema: CompiledSchema,
}

impl RecordValidator {
    /// Compile the embedded checked-in schemas for `kind`.
    pub fn new(kind: RecordKind) -> Result<Self> {
        let schema = match kind {
            RecordKind::Sft => CompiledSchema::Sft {
                v1: compile_schema(SFT_SCHEMA_FILE)?,
                v2: compile_schema(SFT_V2_SCHEMA_FILE)?,
            },
            RecordKind::Dpo => CompiledSchema::Dpo(compile_schema(DPO_SCHEMA_FILE)?),
            RecordKind::Dialogue => CompiledSchema::Dialogue(compile_schema(DIALOGUE_SCHEMA_FILE)?),
        };
        Ok(Self { kind, schema })
    }

    /// The record kind this validator checks.
    pub fn kind(&self) -> RecordKind {
        self.kind
    }

    /// Validate one non-empty JSONL line. The result includes JSON Schema,
    /// deserialization, and cross-field errors.
    pub fn validate_line(&self, line: &str) -> Vec<String> {
        validate_line(line, self.kind, &self.schema)
    }
}

fn compile_schema(file: &str) -> Result<jsonschema::Validator> {
    let schema_json = embedded_schema(file)?;
    jsonschema::options()
        .should_validate_formats(true)
        .build(&schema_json)
        .with_context(|| format!("embedded schema {file} failed to compile"))
}

fn embedded_schema(file: &str) -> Result<Value> {
    // include_str! needs literal paths; a version bump that updates a
    // filename constant but not these paths would silently validate against
    // the previous schema. The generated $id names its file, so check it
    // against the constant instead of trusting the literal.
    let text = if file == SFT_SCHEMA_FILE {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../schemas/sft_record.v1.json"
        ))
    } else if file == SFT_V2_SCHEMA_FILE {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../schemas/sft_record.v2.json"
        ))
    } else if file == DPO_SCHEMA_FILE {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../schemas/dpo_pair.v1.json"
        ))
    } else if file == DIALOGUE_SCHEMA_FILE {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../schemas/dialogue_record.v1.json"
        ))
    } else {
        anyhow::bail!("unknown embedded schema file {file}")
    };
    let schema: Value = serde_json::from_str(text).context("embedded schema failed to parse")?;
    let id_file = schema
        .get("$id")
        .and_then(Value::as_str)
        .and_then(|id| id.rsplit('/').next())
        .unwrap_or_default();
    ensure!(
        id_file == file,
        "embedded schema is {id_file}, expected {file} — bump the include_str! paths with the version"
    );
    Ok(schema)
}

/// Pull the identifying id off a line without full validation — best-effort,
/// used for duplicate detection and diagnostics.
pub fn record_id(line: &str, kind: RecordKind) -> Option<String> {
    serde_json::from_str::<Value>(line)
        .ok()?
        .get(kind.id_key())?
        .as_str()
        .map(str::to_string)
}

/// Deserialization plus cross-field rules, shared by both record kinds.
/// Schema failures usually make deserialization fail too, but not always
/// (e.g. maxItems has no Rust equivalent) — run the cross-field rules
/// whenever the record deserializes so a line reports every rule it breaks,
/// not just the schema's share.
fn typed_errors<T: DeserializeOwned>(
    value: Value,
    schema_failed: bool,
    check: impl FnOnce(&T) -> Vec<String>,
) -> Vec<String> {
    match serde_json::from_value::<T>(value) {
        Ok(record) => check(&record),
        Err(err) if !schema_failed => vec![format!("record failed to deserialize: {err}")],
        Err(_) => Vec::new(),
    }
}

fn validate_with_schema<T: DeserializeOwned>(
    value: Value,
    validator: &jsonschema::Validator,
    check: impl FnOnce(&T) -> Vec<String>,
) -> Vec<String> {
    let mut errors: Vec<String> = validator
        .iter_errors(&value)
        .map(|err| err.to_string())
        .collect();
    let schema_failed = !errors.is_empty();
    errors.extend(typed_errors(value, schema_failed, check));
    errors
}

fn sft_schema_version(value: &Value) -> Result<u32, String> {
    value
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|version| u32::try_from(version).ok())
        .ok_or_else(|| "schema_version must be an integer".to_string())
}

fn validate_line(line: &str, kind: RecordKind, schema: &CompiledSchema) -> Vec<String> {
    let value: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(err) => return vec![format!("invalid JSON: {err}")],
    };

    match (kind, schema) {
        (RecordKind::Sft, CompiledSchema::Sft { v1, v2 }) => match sft_schema_version(&value) {
            Ok(CURRENT_SCHEMA_VERSION) => validate_with_schema(value, v1, sft_cross_field_errors),
            Ok(SFT_V2_SCHEMA_VERSION) => validate_with_schema(value, v2, sft_v2_cross_field_errors),
            Ok(version) => vec![format!("unsupported SFT schema_version {version}")],
            Err(error) => vec![error],
        },
        (RecordKind::Dpo, CompiledSchema::Dpo(validator)) => {
            validate_with_schema(value, validator, dpo_cross_field_errors)
        }
        (RecordKind::Dialogue, CompiledSchema::Dialogue(validator)) => {
            validate_with_schema(value, validator, dialogue_cross_field_errors)
        }
        _ => unreachable!("compiled schema does not match record kind"),
    }
}
