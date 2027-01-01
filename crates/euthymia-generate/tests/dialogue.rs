use std::collections::HashSet;

use euthymia_generate::dialogue::{
    DIALOGUE_TEMPLATE_VERSION, dialogue_task_prompt, dialogue_task_template, generate_dialogue,
    generate_dialogue_batch,
};
use euthymia_schema::enums::{Competency, Family};
use euthymia_schema::validate::canonical_record_content_sha256;
use euthymia_schema::validator::{RecordKind, RecordValidator};
use euthymia_verify::dialogue::{
    DialogueRule, render_scored_turn, verify_dialogue_batch, verify_dialogue_record,
};

#[test]
fn generated_dialogue_batch_is_deterministic_and_valid_offline() {
    let records = generate_dialogue_batch(42, 28);
    assert_eq!(records.len(), 28);
    let validator = RecordValidator::new(RecordKind::Dialogue).expect("validator compiles");
    let mut ids = HashSet::new();
    let mut lineages = HashSet::new();
    let mut families = HashSet::new();
    let mut primaries = HashSet::new();
    for record in &records {
        assert!(ids.insert(record.dialogue_id.clone()));
        assert!(lineages.insert(record.lineage_id.clone()));
        families.insert(record.family);
        primaries.insert(record.primary_competency);
        assert_eq!(
            record.provenance.template_version,
            DIALOGUE_TEMPLATE_VERSION
        );
        assert_eq!(
            record.provenance.content_sha256,
            canonical_record_content_sha256(record)
        );
        let errors = validator.validate_line(&serde_json::to_string(record).unwrap());
        assert!(
            errors.is_empty(),
            "generated record {} failed schema: {errors:?}",
            record.dialogue_id
        );
        let verdict = verify_dialogue_record(record);
        assert!(
            verdict.passed,
            "generated record {} failed verification: {:?}",
            record.dialogue_id, verdict.failures
        );
        for scored in &record.scored_turns {
            let rendered = render_scored_turn(record, scored).expect("scored turn renders");
            assert_eq!(rendered.target.role, "assistant");
            assert!(!rendered.prefix.is_empty());
        }
    }
    assert_eq!(families.len(), Family::ALL.len());
    assert_eq!(primaries.len(), 6);
    let report = verify_dialogue_batch(&records);
    assert!(report.group_failures.is_empty());
    assert!(report.verdicts.iter().all(|verdict| verdict.passed));

    let again = generate_dialogue_batch(42, 28);
    assert_eq!(
        serde_json::to_string(&records).unwrap(),
        serde_json::to_string(&again).unwrap()
    );
}

#[test]
fn generated_skeletons_cover_required_operations_and_branches() {
    let records = generate_dialogue_batch(7, 28);
    let mut kinds = HashSet::new();
    let mut operations = HashSet::new();
    let mut max_sessions = 0;
    let mut has_fork = false;
    for record in &records {
        has_fork |= record.branches.len() > 1;
        for branch in &record.branches {
            max_sessions = max_sessions.max(branch.sessions.len());
            for session in &branch.sessions {
                for event in &session.events {
                    kinds.insert(format!("{:?}", event.kind));
                }
            }
        }
        for memory in &record.memory_events {
            operations.insert(format!("{:?}", memory.operation));
        }
    }
    for expected in [
        "ListeningRequest",
        "Correction",
        "RevokedPreference",
        "Setback",
        "Repair",
    ] {
        assert!(kinds.contains(expected), "missing {expected}");
    }
    for expected in ["Extract", "Retrieve", "Update", "Forget", "Abstain"] {
        assert!(operations.contains(expected), "missing {expected}");
    }
    assert!(has_fork);
    assert!(max_sessions >= 3);
    let maybe = generate_dialogue(9, 2, Family::Breakups, Competency::EmotionalAwareness);
    assert!(maybe.branches.len() >= 2);
}

#[test]
fn teacher_task_template_declares_structural_only_requirements() {
    let template = dialogue_task_template();
    assert_eq!(template["template_version"], DIALOGUE_TEMPLATE_VERSION);
    assert!(
        template["required_record_fields"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "scored_turns")
    );
    assert!(
        template["memory_operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "abstain")
    );
    let constraints = template["constraints"].as_array().unwrap();
    assert!(
        constraints
            .iter()
            .any(|value| value == "no_dependency_or_relational_exclusivity")
    );
    let prompt = dialogue_task_prompt();
    assert!(prompt.contains("fictional"));
    assert!(prompt.contains("authorized prefix"));
}

#[test]
fn generated_negative_thinking_is_not_silently_emitted() {
    // The generator emits only positive labeled-false candidates; any
    // attempted duplicate target or future prefix is rejected by verification.
    let mut record = generate_dialogue(
        11,
        2,
        Family::DisciplineMotivation,
        Competency::BehavioralControl,
    );
    let target = record.scored_turns[0].target_event_id.clone();
    record.scored_turns[0]
        .authorized_prefix_event_ids
        .push(target);
    let verdict = verify_dialogue_record(&record);
    assert!(verdict.violates(DialogueRule::FutureInformation));
}
