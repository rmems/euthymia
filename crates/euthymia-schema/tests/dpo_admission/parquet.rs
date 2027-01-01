use std::{fs, path::Path, sync::Arc};

use parquet::{
    basic::Compression,
    data_type::{ByteArray, ByteArrayType, Int32Type},
    file::{
        properties::WriterProperties,
        writer::{SerializedColumnWriter, SerializedFileWriter},
    },
    schema::{parser::parse_message_type, types::TypePtr},
};
use serde_json::{Map, Value, json};

use super::{Fixture, pair, projection, sft_admission_fixture::Fixture as SftFixture, sha};

fn column_schema(first: &Map<String, Value>) -> TypePtr {
    let mut schema = String::from("message fixture {");
    for (name, value) in first {
        if value.is_number() {
            schema.push_str(&format!(" OPTIONAL INT32 {name};"));
        } else {
            schema.push_str(&format!(" OPTIONAL BINARY {name} (UTF8);"));
        }
    }
    schema.push('}');
    Arc::new(parse_message_type(&schema).unwrap())
}

fn write_value(mut column: SerializedColumnWriter<'_>, value: &Value) {
    if let Some(n) = value.as_i64() {
        column
            .typed::<Int32Type>()
            .write_batch(&[n as i32], Some(&[1]), None)
            .unwrap();
    } else {
        let strings: Vec<_> = value.as_str().map(ByteArray::from).into_iter().collect();
        column
            .typed::<ByteArrayType>()
            .write_batch(&strings, Some(&[strings.len() as i16]), None)
            .unwrap();
    }
    column.close().unwrap();
}

// One row per row group exercises ordering across group boundaries.
pub(super) fn artifact(dir: &Path, label: &str, rows: &[Value]) -> Value {
    let first = rows[0].as_object().unwrap();
    let mut bytes = Vec::new();
    let codec = if label == "train" {
        Compression::SNAPPY
    } else {
        Compression::ZSTD(Default::default())
    };
    let properties = WriterProperties::builder().set_compression(codec).build();
    let mut writer =
        SerializedFileWriter::new(&mut bytes, column_schema(first), Arc::new(properties)).unwrap();
    for row in rows {
        let mut group = writer.next_row_group().unwrap();
        for name in first.keys() {
            write_value(group.next_column().unwrap().unwrap(), &row[name]);
        }
        group.close().unwrap();
    }
    writer.close().unwrap();
    let file = format!("{label}.parquet");
    fs::write(dir.join(&file), &bytes).unwrap();
    json!({"file": file, "sha256": sha(&bytes)})
}

fn declare_dpo(f: &mut Fixture) {
    f.manifest["schema_version"] = json!("euthymia.agoge-admission.v2");
    for (label, rows) in ["train", "validation"].into_iter().zip(&f.splits) {
        f.manifest[label]["parquet"] = artifact(f.dir.path(), label, rows);
    }
    f.stage();
}

#[test]
fn verifies_sft_only_parquet_and_detects_a_resealed_text_change() {
    let mut f = SftFixture::new();
    f.write_pinned_inputs();
    f.manifest["schema_version"] = json!("euthymia.agoge-admission.v2");
    for (label, row) in ["train", "validation"].into_iter().zip(&f.partitions) {
        let mut row = row.clone();
        row["group_id"] = Value::Null;
        f.manifest[label]["parquet"] = artifact(f.dir.path(), label, &[row]);
    }
    let before = fs::read(f.dir.path().join("validation.parquet")).unwrap();
    let output = f.run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        before,
        fs::read(f.dir.path().join("validation.parquet")).unwrap()
    );
    let mut row = f.partitions[1].clone();
    row["text"] = json!("Fictional replacement.");
    f.manifest["validation"]["parquet"] = artifact(f.dir.path(), "validation", &[row]);
    let output = f.run();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("validation Parquet parity") && error.contains("differs from JSONL"));
    assert!(!error.contains("Fictional replacement"));
}

#[test]
fn verifies_ordered_dpo_pairs_in_multiple_row_groups() {
    let mut f = Fixture::new();
    let third = pair(3, "Fictional scenario by the river.");
    let mut review = f.report["reviews"][0].clone();
    review["pair_id"] = third["pair"]["pair_id"].clone();
    f.report["reviews"].as_array_mut().unwrap().push(review);
    f.splits[0].push(projection(&third));
    f.sources.push(third);
    f.manifest["train"]["rows"] = json!(2);
    declare_dpo(&mut f);
    let output = f.run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut rows = f.splits[0].clone();
    rows.reverse();
    f.manifest["train"]["parquet"] = artifact(f.dir.path(), "train", &rows);
    f.rejects(&["train Parquet parity", "JSONL line 1", "differs from JSONL"]);
    f.manifest["train"]["parquet"] = artifact(f.dir.path(), "train", &rows[..1]);
    f.rejects(&["Parquet row count"]);
}

#[test]
fn rejects_changed_pair_fields_and_schema_after_repinning() {
    let mut f = Fixture::new();
    declare_dpo(&mut f);
    for field in [
        "canonical_id",
        "lineage_id",
        "group_id",
        "scenario_id",
        "sft_scenario_id",
        "prompt",
        "chosen",
        "rejected",
        "rejected_failure_mode",
        "preference_rationale",
    ] {
        let mut row = f.splits[1][0].clone();
        row[field] = json!("different");
        f.manifest["validation"]["parquet"] = artifact(f.dir.path(), "validation", &[row]);
        f.rejects(&["validation", "differs from JSONL"]);
    }
    let mut row = f.splits[1][0].clone();
    row.as_object_mut().unwrap().remove("chosen");
    f.manifest["validation"]["parquet"] = artifact(f.dir.path(), "validation", &[row]);
    f.rejects(&["omits a JSONL value"]);
    for (field, value, expected) in [
        ("extra", Value::Null, "differs from JSONL"),
        ("prompt", json!(2), "non-string Parquet column"),
        ("chosen", Value::Null, "differs from JSONL"),
    ] {
        let mut row = f.splits[1][0].clone();
        row[field] = value;
        f.manifest["validation"]["parquet"] = artifact(f.dir.path(), "validation", &[row]);
        f.rejects(&[expected]);
    }
}

#[test]
fn requires_both_pinned_files_for_v2_and_rejects_ambiguous_v1() {
    let mut f = Fixture::new();
    declare_dpo(&mut f);
    f.manifest["schema_version"] = json!("euthymia.agoge-admission.v1");
    f.rejects(&["v1 accepts JSONL only"]);
    f.manifest["schema_version"] = json!("euthymia.agoge-admission.v2");
    let train = f.manifest["train"]
        .as_object_mut()
        .unwrap()
        .remove("parquet")
        .unwrap();
    f.rejects(&["v2 requires both Parquet partitions"]);
    f.manifest["train"]["parquet"] = train;
    f.manifest["train"]["parquet"]["file"] = json!("../train.parquet");
    f.rejects(&["unexpected train Parquet filename"]);
    f.manifest["train"]["parquet"]["file"] = json!("train.parquet");
    let path = f.dir.path().join("train.parquet");
    fs::write(&path, b"invalid parquet").unwrap();
    f.rejects(&["Parquet partition SHA-256"]);
    f.manifest["train"]["parquet"]["sha256"] = json!(sha(b"invalid parquet"));
    f.rejects(&["invalid Parquet file"]);
    fs::remove_file(path).unwrap();
    f.rejects(&["open Parquet partition"]);
}

#[test]
fn rejects_an_explicit_null_parquet_declaration_in_v1() {
    let mut f = Fixture::new();
    f.stage();
    f.manifest["train"]["parquet"] = Value::Null;
    f.rejects(&["invalid DPO handoff manifest"]);
}

#[test]
fn enforces_the_configured_snapshot_budget_from_the_cli() {
    let mut f = Fixture::new();
    declare_dpo(&mut f);
    let run = |limit: &str| {
        f.command()
            .env("EUTHYMIA_PARQUET_MAX_BYTES", limit)
            .output()
            .unwrap()
    };
    let bytes = ["train.parquet", "validation.parquet"]
        .map(|file| fs::metadata(f.dir.path().join(file)).unwrap().len());
    let limit = bytes[0].max(bytes[1]);
    assert!(run(&limit.to_string()).status.success());
    for (setting, diagnostic) in [
        ((limit - 1).to_string(), "exceeds snapshot byte limit"),
        ("invalid".into(), "must be a byte count"),
    ] {
        let output = run(&setting);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(diagnostic));
    }
}
