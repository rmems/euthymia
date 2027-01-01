//! JSON Schema generation (D1). The Rust types are the source of truth;
//! these functions render the checked-in `schemas/*.v<N>.json` files and are
//! shared by `schema-gen` and the drift test.

use std::fs;
use std::path::{Path, PathBuf};

use schemars::schema_for;
use serde_json::{Value, json};

use crate::records::{
    CURRENT_SCHEMA_VERSION, DpoPairRecord, SFT_V2_SCHEMA_VERSION, SFT_V3_SCHEMA_VERSION, SftRecord,
    SftRecordV2, SftRecordV3,
};

/// Checked-in filename for the SFT v1 record schema (version in the name, D1).
pub const SFT_SCHEMA_FILE: &str = "sft_record.v1.json";
/// Checked-in filename for the SFT v2 record schema (version in the name).
pub const SFT_V2_SCHEMA_FILE: &str = "sft_record.v2.json";
/// Checked-in filename for the SFT v3 record schema (version in the name).
pub const SFT_V3_SCHEMA_FILE: &str = "sft_record.v3.json";
/// Checked-in filename for the DPO pair schema (version in the name, D1).
pub const DPO_SCHEMA_FILE: &str = "dpo_pair.v1.json";

fn schema_id(file: &str) -> String {
    format!("https://github.com/rmems/euthymia/blob/main/schemas/{file}")
}

/// Render the full JSON Schema document for a record type at its own pinned
/// version, `$id` included. The checked-in filename must carry that version.
fn record_schema<T: schemars::JsonSchema>(file: &str, version: u32) -> Value {
    assert!(
        file.contains(&format!(".v{version}.")),
        "schema filename must carry the record version"
    );
    let mut schema = serde_json::to_value(schema_for!(T)).expect("schema serializes");
    schema
        .as_object_mut()
        .expect("root schema is an object")
        .insert("$id".into(), json!(schema_id(file)));
    schema
}

/// The full JSON Schema document for [`SftRecord`].
pub fn sft_record_schema() -> Value {
    record_schema::<SftRecord>(SFT_SCHEMA_FILE, CURRENT_SCHEMA_VERSION)
}

/// Channel/surface rules applied to a provenance definition. Shared by schema
/// v2 (`ProvenanceV2`) and schema v3 (`ProvenanceV3`).
fn apply_generation_rules(schema: &mut Value, provenance_def: &str) {
    use crate::enums::{HYPERAGENT_MODELS, OPENROUTER_MODEL, TeacherChannel};
    let model_rule = |channel: TeacherChannel, models: &[&str]| {
        json!({
            "if": {"properties": {"channel": {"const": channel}}},
            "then": {"properties": {"model_identity": {"enum": models}}}
        })
    };
    let surface_rule = |channel: TeacherChannel| {
        json!({
            "if": {"properties": {"generation_surface": {"const": channel}}},
            "then": {"required": ["teacher"], "properties": {
                "teacher": {"type": "object", "properties": {"channel": {"const": channel}}}
            }}
        })
    };
    let teacher_channel_rule = |channel: TeacherChannel| {
        json!({
            "if": {"required": ["teacher"], "properties": {
                "teacher": {"type": "object", "required": ["channel"], "properties": {
                    "channel": {"const": channel}
                }}
            }},
            "then": {"properties": {"generation_surface": {"const": channel}}}
        })
    };
    schema["$defs"][provenance_def]["allOf"] = json!([
        surface_rule(TeacherChannel::Hyperagent),
        surface_rule(TeacherChannel::OpenRouter),
        teacher_channel_rule(TeacherChannel::Hyperagent),
        teacher_channel_rule(TeacherChannel::OpenRouter)
    ]);
    schema["$defs"]["TeacherProvenanceV2"]["allOf"] = json!([
        model_rule(TeacherChannel::Hyperagent, &HYPERAGENT_MODELS),
        model_rule(TeacherChannel::OpenRouter, &[OPENROUTER_MODEL])
    ]);
}

/// The full JSON Schema document for [`SftRecordV2`].
pub fn sft_record_v2_schema() -> Value {
    let mut schema = record_schema::<SftRecordV2>(SFT_V2_SCHEMA_FILE, SFT_V2_SCHEMA_VERSION);
    apply_generation_rules(&mut schema, "ProvenanceV2");
    schema
}

/// The full JSON Schema document for [`SftRecordV3`].
pub fn sft_record_v3_schema() -> Value {
    let mut schema = record_schema::<SftRecordV3>(SFT_V3_SCHEMA_FILE, SFT_V3_SCHEMA_VERSION);
    apply_generation_rules(&mut schema, "ProvenanceV3");
    schema
}

/// The full JSON Schema document for [`DpoPairRecord`].
pub fn dpo_pair_schema() -> Value {
    record_schema::<DpoPairRecord>(DPO_SCHEMA_FILE, CURRENT_SCHEMA_VERSION)
}

/// Canonical checked-in rendering: pretty JSON, trailing newline.
pub fn render_schema(schema: &Value) -> String {
    let mut rendered = serde_json::to_string_pretty(schema).expect("schema renders");
    rendered.push('\n');
    rendered
}

/// The checked-in `schemas/` directory at the workspace root.
pub fn schemas_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("schemas")
}

/// Write both schema files under `dir` in canonical rendering. Used by
/// `schema-gen`. Both documents are rendered up front and each file lands via
/// a temporary file + rename, so readers never see a partially written schema
/// and a render failure leaves both checked-in files untouched.
pub fn write_schemas(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let rendered = [
        (SFT_SCHEMA_FILE, render_schema(&sft_record_schema())),
        (SFT_V2_SCHEMA_FILE, render_schema(&sft_record_v2_schema())),
        (SFT_V3_SCHEMA_FILE, render_schema(&sft_record_v3_schema())),
        (DPO_SCHEMA_FILE, render_schema(&dpo_pair_schema())),
    ];
    for (file, contents) in rendered {
        let target = dir.join(file);
        // Per-process staging name: overlapping schema-gen runs must not
        // truncate each other's temp file.
        let temp = dir.join(format!(".{file}.{}.tmp", std::process::id()));
        fs::write(&temp, contents)?;
        fs::rename(&temp, &target)?;
    }
    Ok(())
}
