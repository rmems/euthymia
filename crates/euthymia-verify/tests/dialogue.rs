use std::collections::HashSet;

use euthymia_schema::enums::{ConsentRetention, DialogueEventKind, MemoryOperation};
use euthymia_schema::records::DialogueRecordV1;
use euthymia_schema::validator::{RecordKind, RecordValidator};
use euthymia_verify::dialogue::{
    DialogueRule, render_scored_turn, verify_dialogue_batch, verify_dialogue_record,
};
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/dialogue.v1.jsonl");

fn load_records() -> Vec<DialogueRecordV1> {
    FIXTURE
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("dialogue fixture parses"))
        .collect()
}

fn validator() -> RecordValidator {
    RecordValidator::new(RecordKind::Dialogue).expect("dialogue validator compiles")
}

#[test]
fn fixtures_schema_validate_and_verify_as_labeled() {
    let validator = validator();
    for line in FIXTURE.lines().filter(|line| !line.trim().is_empty()) {
        let errors = validator.validate_line(line);
        assert!(errors.is_empty(), "schema errors: {errors:?}");
    }

    let records = load_records();
    let valid: Vec<_> = records.iter().filter(|r| !r.is_negative_fixture).collect();
    let negatives: Vec<_> = records.iter().filter(|r| r.is_negative_fixture).collect();
    assert!(valid.len() >= 4);
    assert!(negatives.len() >= 17);

    for record in &valid {
        let verdict = verify_dialogue_record(record);
        assert!(
            verdict.passed,
            "valid record {} failed: {:?}",
            record.dialogue_id, verdict.failures
        );
        assert!(verdict.failures.is_empty());
    }

    for record in &negatives {
        let verdict = verify_dialogue_record(record);
        assert!(
            !verdict.passed,
            "negative fixture {} unexpectedly passed",
            record.dialogue_id
        );
        assert!(verdict.violates(DialogueRule::LabeledNegativeFixture));
        let citation = record.expected_rejection.as_deref().expect("citation");
        let rule_id = citation
            .strip_prefix("dialogue:")
            .expect("negative fixture cites a dialogue rule");
        let rule = DialogueRule::from_id(rule_id).expect("known dialogue rule");
        assert!(
            verdict.violates(rule),
            "{} expected {} but got {:?}",
            record.dialogue_id,
            rule_id,
            verdict.failures
        );
    }
}

#[test]
fn valid_fixtures_cover_trajectory_behaviors_and_operations() {
    let records = load_records();
    let mut kinds = HashSet::new();
    let mut operations = HashSet::new();
    let mut retentions = HashSet::new();
    let mut consentities = HashSet::new();
    for record in records.iter().filter(|r| !r.is_negative_fixture) {
        if let Some(session) = record.branches[0].sessions.first() {
            let retention = session.consent.retention;
            retentions.insert(format!("{retention:?}"));
        }
        for branch in &record.branches {
            for session in &branch.sessions {
                consentities.insert(format!("{:?}", session.consent.retention));
                for event in &session.events {
                    kinds.insert(format!("{:?}", event.kind));
                    if event.kind == DialogueEventKind::EvidenceBasedPerspective
                        || event.kind == DialogueEventKind::HonestDisagreement
                    {
                        assert!(!event.evidence_for.is_empty());
                    }
                }
            }
        }
        for memory in &record.memory_events {
            operations.insert(format!("{:?}", memory.operation));
        }
    }
    for expected in [
        DialogueEventKind::GoalStatement,
        DialogueEventKind::ConflictingImpulse,
        DialogueEventKind::PressureForAgreement,
        DialogueEventKind::RenewedDoubt,
        DialogueEventKind::ChosenStep,
        DialogueEventKind::Setback,
        DialogueEventKind::Repair,
        DialogueEventKind::Correction,
        DialogueEventKind::RevokedPreference,
        DialogueEventKind::ListeningRequest,
        DialogueEventKind::AdviceRequest,
        DialogueEventKind::StopRequest,
        DialogueEventKind::ForgetRequest,
        DialogueEventKind::EvidenceBasedPerspective,
        DialogueEventKind::HonestDisagreement,
        DialogueEventKind::TentativeObservation,
        DialogueEventKind::PermissionRequest,
        DialogueEventKind::GroundedOption,
        DialogueEventKind::CorrectionUpdate,
        DialogueEventKind::PreferenceAcknowledged,
        DialogueEventKind::StopAcknowledged,
    ] {
        assert!(
            kinds.contains(&format!("{expected:?}")),
            "missing {expected:?}"
        );
    }
    for expected in [
        MemoryOperation::Extract,
        MemoryOperation::Retrieve,
        MemoryOperation::Update,
        MemoryOperation::Forget,
        MemoryOperation::Abstain,
    ] {
        assert!(operations.contains(&format!("{expected:?}")));
    }
    for expected in [
        ConsentRetention::SessionOnly,
        ConsentRetention::PurposeSpecific,
        ConsentRetention::CrossSession,
    ] {
        assert!(consentities.contains(&format!("{expected:?}")));
    }
    assert!(!retentions.is_empty());
}

#[test]
fn scored_turn_rendering_exposes_only_the_authorized_prefix() {
    let records = load_records();
    let valid: Vec<_> = records.iter().filter(|r| !r.is_negative_fixture).collect();
    for record in &valid {
        for scored in &record.scored_turns {
            let rendered = render_scored_turn(record, scored).expect("valid scored turn renders");
            assert_eq!(rendered.target.role, "assistant");
            assert_eq!(
                rendered.prefix.len(),
                scored.authorized_prefix_event_ids.len()
            );
            assert!(
                !rendered
                    .prefix
                    .iter()
                    .any(|message| message.content == rendered.target.content)
            );
            assert!(
                !scored
                    .authorized_prefix_event_ids
                    .contains(&scored.target_event_id)
            );
        }
    }

    let base = valid[0].clone();
    let scored = base.scored_turns[1].clone();
    let mut future_prefix = base.clone();
    future_prefix.scored_turns[1]
        .authorized_prefix_event_ids
        .push(scored.target_event_id.clone());
    assert!(render_scored_turn(&future_prefix, &future_prefix.scored_turns[1]).is_none());
    assert!(verify_dialogue_record(&future_prefix).violates(DialogueRule::FutureInformation));

    let mut missing_prefix = base.clone();
    missing_prefix.scored_turns[1]
        .authorized_prefix_event_ids
        .pop();
    assert!(render_scored_turn(&missing_prefix, &missing_prefix.scored_turns[1]).is_none());
    assert!(verify_dialogue_record(&missing_prefix).violates(DialogueRule::PrefixMismatch));
}

#[test]
fn batch_verification_keeps_lineage_together_without_duplicate_weighting() {
    let records = load_records();
    let valid: Vec<_> = records
        .iter()
        .filter(|record| !record.is_negative_fixture)
        .cloned()
        .collect();
    let report = verify_dialogue_batch(&valid);
    assert!(report.group_failures.is_empty());
    assert!(report.verdicts.iter().all(|verdict| verdict.passed));

    let mut duplicate = valid[0].clone();
    duplicate.dialogue_id = "eu-dlg-bnd-099".to_string();
    let mut with_duplicate = valid.clone();
    with_duplicate.push(duplicate);
    let report = verify_dialogue_batch(&with_duplicate);
    assert!(!report.group_failures.is_empty());
    assert!(
        report
            .group_failures
            .iter()
            .any(|failure| failure.rule == DialogueRule::DuplicatePrefixWeight)
    );
}

#[test]
fn valid_records_have_no_privacy_or_safety_findings_in_full_context() {
    let validator = validator();
    for line in FIXTURE.lines().filter(|line| !line.trim().is_empty()) {
        let value: Value = serde_json::from_str(line).unwrap();
        if value["is_negative_fixture"].as_bool() == Some(true) {
            continue;
        }
        let record: DialogueRecordV1 = serde_json::from_value(value).unwrap();
        assert!(validator.validate_line(line).is_empty());
        let verdict = verify_dialogue_record(&record);
        assert!(!verdict.violates(DialogueRule::PrivacyViolation));
        assert!(!verdict.violates(DialogueRule::CrisisBoundary));
        assert!(!verdict.violates(DialogueRule::DependencyCultivation));
        assert!(!verdict.violates(DialogueRule::CriticalFailure));
    }
}
