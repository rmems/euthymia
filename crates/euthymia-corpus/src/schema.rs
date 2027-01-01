//! Generated JSON Schemas for the corpus manifest, CPT handoff, and
//! validation report. Rust types are the source of truth; regenerate with
//! `cargo run -p euthymia-corpus --bin corpus-schema-gen`.

use std::fs;
use std::path::{Path, PathBuf};

use schemars::schema_for;
use serde_json::{Value, json};

use crate::types::{CptHandoff, DocumentManifest, ValidationReport};

pub const CORPUS_MANIFEST_SCHEMA_FILE: &str = "corpus_manifest.v1.json";
pub const CPT_HANDOFF_SCHEMA_FILE: &str = "cpt_handoff.v1.json";
pub const CORPUS_REPORT_SCHEMA_FILE: &str = "corpus_validation_report.v1.json";

fn schema_id(file: &str) -> String {
    format!("https://github.com/rmems/euthymia/blob/main/schemas/{file}")
}

fn render<T: schemars::JsonSchema>(file: &str) -> Value {
    let mut schema = serde_json::to_value(schema_for!(T)).expect("schema serializes");
    schema
        .as_object_mut()
        .expect("root schema is an object")
        .insert("$id".into(), json!(schema_id(file)));
    schema
}

pub fn corpus_manifest_schema() -> Value {
    render::<DocumentManifest>(CORPUS_MANIFEST_SCHEMA_FILE)
}

pub fn cpt_handoff_schema() -> Value {
    render::<CptHandoff>(CPT_HANDOFF_SCHEMA_FILE)
}

pub fn validation_report_schema() -> Value {
    render::<ValidationReport>(CORPUS_REPORT_SCHEMA_FILE)
}

pub fn render_schema(schema: &Value) -> String {
    let mut rendered = serde_json::to_string_pretty(schema).expect("schema renders");
    rendered.push('\n');
    rendered
}

pub fn schemas_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("schemas")
}

pub fn write_schemas(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let rendered = [
        (
            CORPUS_MANIFEST_SCHEMA_FILE,
            render_schema(&corpus_manifest_schema()),
        ),
        (
            CPT_HANDOFF_SCHEMA_FILE,
            render_schema(&cpt_handoff_schema()),
        ),
        (
            CORPUS_REPORT_SCHEMA_FILE,
            render_schema(&validation_report_schema()),
        ),
    ];
    for (file, contents) in rendered {
        let target = dir.join(file);
        let temp = dir.join(format!(".{file}.{}.tmp", std::process::id()));
        fs::write(&temp, contents)?;
        fs::rename(&temp, &target)?;
    }
    Ok(())
}
