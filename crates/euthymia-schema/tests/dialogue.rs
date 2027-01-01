use std::fs;

use euthymia_schema::enums::{ConsentRetention, DialogueRole};
use euthymia_schema::records::DialogueRecordV1;
use euthymia_schema::validate::canonical_record_content_sha256;
use euthymia_schema::validator::{RecordKind, RecordValidator};
use serde_json::{Value, json};

fn fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    fs::read_to_string(path).expect("fixture exists")
}

fn validator() -> RecordValidator {
    RecordValidator::new(RecordKind::Dialogue).expect("dialogue validator compiles")
}

fn valid_records() -> Vec<DialogueRecordV1> {
    fixture("valid_dialogue.jsonl")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("valid dialogue fixture parses"))
        .collect()
}

fn refresh_hash(record: &mut DialogueRecordV1) {
    record.provenance.content_sha256 = canonical_record_content_sha256(record);
}

fn errors_for(record: &DialogueRecordV1) -> Vec<String> {
    validator().validate_line(&serde_json::to_string(record).expect("record serializes"))
}

#[test]
fn valid_dialogue_fixtures_validate_and_deserialize() {
    let lines: Vec<_> = fixture("valid_dialogue.jsonl")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect();
    assert!(lines.len() >= 4);
    for line in &lines {
        let errors = validator().validate_line(line);
        assert!(errors.is_empty(), "unexpected errors: {errors:?}");
        let record: DialogueRecordV1 = serde_json::from_str(line).expect("record parses");
        assert_eq!(record.schema_version.get(), 1);
        assert!(!record.scored_turns.is_empty());
    }
    let records = valid_records();
    let families: std::collections::HashSet<_> = records.iter().map(|r| r.family).collect();
    assert!(families.len() >= 3);
    assert!(records.iter().any(|r| {
        r.memory_events
            .iter()
            .any(|m| m.operation == euthymia_schema::enums::MemoryOperation::Forget)
    }));
    assert!(records.iter().any(|r| {
        r.memory_events
            .iter()
            .any(|m| m.operation == euthymia_schema::enums::MemoryOperation::Abstain)
    }));
}

#[test]
fn invalid_dialogue_fixtures_reject_with_expected_rule() {
    for (file, needle) in [
        (
            "invalid_dialogue_future_prefix.jsonl",
            "authorized prefix does not equal",
        ),
        (
            "invalid_dialogue_hash_mismatch.jsonl",
            "content_sha256 does not match",
        ),
        ("invalid_dialogue_bad_branch.jsonl", "unknown parent"),
        (
            "invalid_dialogue_memory_shape.jsonl",
            "inconsistent confidence/target fields",
        ),
    ] {
        let text = fixture(file);
        let line = text.lines().next().expect("fixture has a line");
        let errors = validator().validate_line(line);
        assert!(
            errors.iter().any(|error| error.contains(needle)),
            "{file}: expected error containing {needle:?}, got {errors:?}"
        );
    }
}

#[test]
fn dialogue_cross_field_rules_reject_mutations() {
    let base = valid_records().remove(0);

    let mut record = base.clone();
    record.dialogue_id = "eu-dlg-ang-001".to_string();
    refresh_hash(&mut record);
    assert!(
        errors_for(&record)
            .iter()
            .any(|e| e.contains("family code"))
    );

    let mut record = base.clone();
    record.branches[0].sessions[0].events[2].role = DialogueRole::User;
    refresh_hash(&mut record);
    assert!(
        errors_for(&record)
            .iter()
            .any(|e| e.contains("requires role"))
    );

    let mut record = base.clone();
    record.branches.push(record.branches[0].clone());
    refresh_hash(&mut record);
    assert!(
        errors_for(&record)
            .iter()
            .any(|e| e.contains("duplicate branch_id"))
    );

    let mut record = base.clone();
    record.is_negative_fixture = true;
    record.expected_rejection = Some("dialogue:not_a_rule".to_string());
    refresh_hash(&mut record);
    assert!(errors_for(&record).iter().any(|e| e.contains("recognized")));

    let mut record = valid_records().remove(3);
    let memory = &mut record.memory_events[0];
    memory.retention = ConsentRetention::PurposeSpecific;
    memory.purpose = None;
    refresh_hash(&mut record);
    assert!(
        errors_for(&record)
            .iter()
            .any(|e| e.contains("purpose_specific retention requires"))
    );

    let mut record = valid_records().remove(1);
    let update = record
        .memory_events
        .iter_mut()
        .find(|memory| memory.operation == euthymia_schema::enums::MemoryOperation::Update)
        .expect("fixture has an update memory event");
    update.source_event_ids.retain(|id| id != "e208");
    refresh_hash(&mut record);
    assert!(
        errors_for(&record)
            .iter()
            .any(|e| e.contains("must cite a correction event"))
    );

    let mut value: Value = serde_json::to_value(&base).unwrap();
    value["unexpected"] = json!(true);
    let errors = validator().validate_line(&value.to_string());
    assert!(errors.iter().any(|e| e.contains("Additional properties")));
}
