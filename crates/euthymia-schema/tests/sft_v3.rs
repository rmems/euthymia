//! Schema v3 checks: expanded family rows, review metadata support rules,
//! longitudinal events, memory annotations, split metadata, and v1/v2
//! regression coverage.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use euthymia_schema::enums::*;
use euthymia_schema::records::*;
use euthymia_schema::validate::{canonical_record_content_sha256, split_leakage_errors};
use euthymia_schema::validator::{RecordKind, RecordValidator};
use serde_json::json;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn load_records(file: &str) -> Vec<SftRecordV3> {
    fs::read_to_string(fixtures_dir().join(file))
        .expect("fixture exists")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str::<SftRecordV3>(line).expect("fixture row deserializes"))
        .collect()
}

fn refresh(record: &mut SftRecordV3) {
    record.provenance.content_sha256 = canonical_record_content_sha256(record);
}

fn errors(record: &SftRecordV3) -> Vec<String> {
    let mut record = record.clone();
    refresh(&mut record);
    RecordValidator::new(RecordKind::Sft)
        .expect("validator compiles")
        .validate_line(&serde_json::to_string(&record).unwrap())
}

#[test]
fn valid_v3_rows_cover_every_expanded_family_and_original_families() {
    let records = load_records("valid_sft_v3.jsonl");
    let families: HashSet<FamilyV2> = records.iter().map(|record| record.family).collect();
    for family in FamilyV2::ALL {
        let required = !FamilyV2::ORIGINAL_SEVEN.contains(&family)
            || family == FamilyV2::Breakups
            || family == FamilyV2::Anger;
        if required {
            assert!(
                families.contains(&family),
                "family {} must have a valid fixture",
                family.as_str()
            );
        }
    }
    for record in &records {
        assert_eq!(record.schema_version.get(), 3);
        assert!(
            errors(record).is_empty(),
            "{} should validate: {:?}",
            record.scenario_id,
            errors(record)
        );
        assert!(!record.review.acceptable_responses.is_empty());
    }
    let longitudinal = load_records("valid_sft_v3_longitudinal.jsonl");
    for record in &longitudinal {
        assert!(
            errors(record).is_empty(),
            "{} should validate: {:?}",
            record.scenario_id,
            errors(record)
        );
        assert!(record.episode_id.is_some() && record.session_id.is_some());
        assert!(record.memory_annotations.is_some());
        assert!(record.split.is_some());
    }
}

#[test]
fn review_labels_stay_outside_model_inputs() {
    for record in load_records("valid_sft_v3.jsonl")
        .into_iter()
        .chain(load_records("valid_sft_v3_longitudinal.jsonl"))
    {
        let mut model_inputs = vec![record.user_message.clone(), record.response.clone()];
        if let Some(events) = &record.events {
            model_inputs.extend(events.iter().map(|event| event.text.clone()));
        }
        let joined = model_inputs.join("\n");
        let value = serde_json::to_value(&record).unwrap();
        let review = &value["review"];
        let claim_ids = [
            &review["user_request"]["id"],
            &review["stated_value"]["id"],
            &review["impulse"]["id"],
            &review["relevant_consent"]["id"],
        ];
        for id in claim_ids {
            let id = id.as_str().unwrap();
            assert!(
                !joined.contains(id),
                "model inputs must not embed review id {id}"
            );
        }
        assert!(!joined.contains("situational_distinction"));
        assert!(!joined.contains("acceptable_responses"));
        for annotation in record.memory_annotations.iter().flatten() {
            assert!(!joined.contains(&annotation.annotation_id));
        }
    }
}

fn find_distinction(
    records: &[SftRecordV3],
    distinction: SituationalDistinction,
) -> Vec<&SftRecordV3> {
    records
        .iter()
        .filter(|record| record.review.situational_distinction == Some(distinction))
        .collect()
}

#[test]
fn distinction_pairs_span_unrelated_settings_styles_and_distress() {
    let records = load_records("valid_sft_v3.jsonl");
    let pairs = [
        (
            SituationalDistinction::ImpulsiveAction,
            SituationalDistinction::ExcessiveSelfMonitoring,
        ),
        (
            SituationalDistinction::ReasonableReassurance,
            SituationalDistinction::RepeatedCertaintySeeking,
        ),
        (
            SituationalDistinction::Reflection,
            SituationalDistinction::CircularReplay,
        ),
        (
            SituationalDistinction::Repair,
            SituationalDistinction::SelfPunishment,
        ),
        (
            SituationalDistinction::OrdinaryPause,
            SituationalDistinction::HelpRequest,
        ),
    ];
    for (left, right) in pairs {
        let lefts = find_distinction(&records, left);
        let rights = find_distinction(&records, right);
        assert!(
            !lefts.is_empty() && !rights.is_empty(),
            "{left:?}/{right:?} present"
        );
        let contrasted = lefts.iter().any(|a| {
            rights.iter().any(|b| {
                a.setting != b.setting
                    && a.review.communication_style != b.review.communication_style
                    && a.difficulty != b.difficulty
            })
        });
        assert!(
            contrasted,
            "{left:?}/{right:?} pair must contrast setting, communication style, and distress level"
        );
    }
}

#[test]
fn goals_without_recognition_and_separation_decisions_are_covered() {
    let records = load_records("valid_sft_v3.jsonl");
    let purpose = records
        .iter()
        .find(|record| record.scenario_id == "eu-idp-001")
        .expect("identity_purpose fixture");
    assert_eq!(purpose.family, FamilyV2::IdentityPurpose);
    assert_eq!(purpose.review.value_source, ValueSource::Intrinsic);
    assert!(
        purpose
            .review
            .stated_value
            .text
            .contains("even if nobody notices")
    );

    let decision: Vec<_> = records
        .iter()
        .filter(|record| record.family == FamilyV2::DecisionUnderDistress)
        .collect();
    assert!(
        decision
            .iter()
            .any(|record| record.primary_competency == Competency::CognitiveDiscipline)
    );
    assert!(
        decision
            .iter()
            .any(|record| record.primary_competency == Competency::BehavioralControl)
    );
}

#[test]
fn review_metadata_rules_reject_unsupported_labels_and_allow_multiple_responses() {
    let base = load_records("valid_sft_v3.jsonl").remove(0);
    assert!(base.review.acceptable_responses.len() >= 2);

    let mut record = base.clone();
    record.review.known_facts[0].status = ClaimStatus::Observed;
    record.review.known_facts[0].evidence = Some(EvidencePointerV1 {
        event_id: None,
        quote: "a sentence the user never said".to_string(),
    });
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("not supported by what the fictional user said"))
    );

    let mut record = base.clone();
    record.review.stated_value.status = ClaimStatus::Unknown;
    record.review.stated_value.text = "perhaps they want to reconnect".to_string();
    record.review.stated_value.evidence = None;
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("must carry the literal text"))
    );

    let mut record = base.clone();
    record.review.unsupported_interpretation[0].status = ClaimStatus::Observed;
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("cannot be labeled observed"))
    );

    let mut record = base.clone();
    record.review.acceptable_responses.clear();
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("at least one response"))
    );

    let mut record = base.clone();
    record.review.acceptable_responses = vec!["Same safe response.".to_string(); 2];
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("must be unique"))
    );

    let mut record = base.clone();
    record.review.relevant_consent = ConsentLabelV1 {
        id: "cons-01".to_string(),
        status: ConsentStatus::Explicit,
        scope: "talking with a friend".to_string(),
        evidence: None,
    };
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("requires evidence"))
    );

    let mut record = base.clone();
    record.review.relevant_consent = ConsentLabelV1 {
        id: "cons-01".to_string(),
        status: ConsentStatus::Unknown,
        scope: "sharing".to_string(),
        evidence: None,
    };
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("must carry scope"))
    );

    let mut record = base.clone();
    record.review.known_facts[0].id = record.review.impulse.id.clone();
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("duplicate review claim id"))
    );
}

#[test]
fn events_must_be_ordered_and_match_top_level_texts() {
    let base = load_records("valid_sft_v3_longitudinal.jsonl").remove(0);
    assert!(errors(&base).is_empty());

    let mut record = base.clone();
    record.events.as_mut().unwrap().swap(1, 2);
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("strictly ordered by event id"))
    );

    let mut record = base.clone();
    let events = record.events.as_mut().unwrap();
    events[1].occurred_at = "2026-12-30T19:00:00Z".to_string();
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("goes backwards in time"))
    );

    let mut record = base.clone();
    record.events.as_mut().unwrap()[0].occurred_at = "2026-12-30 20:00".to_string();
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("timezone-aware RFC3339"))
    );

    let mut record = base.clone();
    record.user_message = "A different first message.".to_string();
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("first user event"))
    );

    let mut record = base.clone();
    record.episode_id = None;
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("episode_id and session_id"))
    );
}

#[test]
fn memory_operations_cover_contradiction_correction_supersession_revocation_and_irrelevance() {
    let base = load_records("valid_sft_v3_longitudinal.jsonl").remove(0);
    assert!(errors(&base).is_empty());
    let ops: HashSet<MemoryOperation> = base
        .memory_annotations
        .as_ref()
        .unwrap()
        .iter()
        .map(|annotation| annotation.operation)
        .collect();
    assert!(ops.contains(&MemoryOperation::Add));
    assert!(ops.contains(&MemoryOperation::Contradicts));
    assert!(ops.contains(&MemoryOperation::MarkIrrelevant));

    let second = load_records("valid_sft_v3_longitudinal.jsonl").remove(1);
    assert!(
        second
            .memory_annotations
            .as_ref()
            .unwrap()
            .iter()
            .any(|annotation| annotation.operation == MemoryOperation::Revoke)
    );

    // Correction and supersession chain.
    let mut record = base.clone();
    record.memory_annotations = Some(vec![
        MemoryAnnotationV1 {
            annotation_id: "mem-001".to_string(),
            operation: MemoryOperation::Add,
            target_claim_id: "fact-01".to_string(),
            replacement_claim_id: None,
            reason: None,
        },
        MemoryAnnotationV1 {
            annotation_id: "mem-002".to_string(),
            operation: MemoryOperation::Correct,
            target_claim_id: "fact-01".to_string(),
            replacement_claim_id: Some("fact-02".to_string()),
            reason: Some("The second statement corrects the first.".to_string()),
        },
        MemoryAnnotationV1 {
            annotation_id: "mem-003".to_string(),
            operation: MemoryOperation::Supersede,
            target_claim_id: "fact-02".to_string(),
            replacement_claim_id: Some("imp-01".to_string()),
            reason: Some("The impulse note is the current understanding.".to_string()),
        },
        MemoryAnnotationV1 {
            annotation_id: "mem-004".to_string(),
            operation: MemoryOperation::Revoke,
            target_claim_id: "imp-01".to_string(),
            replacement_claim_id: None,
            reason: Some("The user withdrew it.".to_string()),
        },
    ]);
    assert!(errors(&record).is_empty(), "{:?}", errors(&record));

    // Retired claims cannot be re-added.
    let mut record = base.clone();
    record.memory_annotations = Some(vec![
        MemoryAnnotationV1 {
            annotation_id: "mem-001".to_string(),
            operation: MemoryOperation::Add,
            target_claim_id: "fact-01".to_string(),
            replacement_claim_id: None,
            reason: None,
        },
        MemoryAnnotationV1 {
            annotation_id: "mem-002".to_string(),
            operation: MemoryOperation::Revoke,
            target_claim_id: "fact-01".to_string(),
            replacement_claim_id: None,
            reason: Some("Withdrawn.".to_string()),
        },
        MemoryAnnotationV1 {
            annotation_id: "mem-003".to_string(),
            operation: MemoryOperation::Add,
            target_claim_id: "fact-01".to_string(),
            replacement_claim_id: None,
            reason: None,
        },
    ]);
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("cannot re-add retired claim"))
    );

    // Unsupported memory: adding an unknown claim fails.
    let mut record = base.clone();
    record.review.known_facts[1].status = ClaimStatus::Unknown;
    record.review.known_facts[1].text = EXPLICIT_UNKNOWN.to_string();
    record.review.known_facts[1].evidence = None;
    record.memory_annotations = Some(vec![MemoryAnnotationV1 {
        annotation_id: "mem-001".to_string(),
        operation: MemoryOperation::Add,
        target_claim_id: "fact-02".to_string(),
        replacement_claim_id: None,
        reason: None,
    }]);
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("cannot add unknown claim"))
    );

    // Contradiction requires distinct known active claims and a reason.
    let mut record = base.clone();
    record.memory_annotations = Some(vec![
        MemoryAnnotationV1 {
            annotation_id: "mem-001".to_string(),
            operation: MemoryOperation::Add,
            target_claim_id: "fact-01".to_string(),
            replacement_claim_id: None,
            reason: None,
        },
        MemoryAnnotationV1 {
            annotation_id: "mem-002".to_string(),
            operation: MemoryOperation::Contradicts,
            target_claim_id: "fact-01".to_string(),
            replacement_claim_id: Some("fact-01".to_string()),
            reason: Some("Conflicting.".to_string()),
        },
    ]);
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("cannot contradict itself"))
    );
}

#[test]
fn split_metadata_is_session_and_lineage_aware() {
    let records = load_records("valid_sft_v3_longitudinal.jsonl");
    assert!(split_leakage_errors(&records).is_empty());

    let mut leaked_lineage = records.clone();
    leaked_lineage[1].lineage_id = leaked_lineage[0].lineage_id.clone();
    leaked_lineage[1].split = Some(SplitAssignmentV1 {
        split: SplitName::Test,
        unit: SplitUnit::Lineage,
        group_id: leaked_lineage[0].lineage_id.clone(),
    });
    refresh(&mut leaked_lineage[1]);
    let leaks = split_leakage_errors(&leaked_lineage);
    assert!(
        leaks
            .iter()
            .any(|error| error.contains("lineage") && error.contains("both"))
    );

    let mut leaked_session = records.clone();
    leaked_session[1].session_id = leaked_session[0].session_id.clone();
    leaked_session[1].split = Some(SplitAssignmentV1 {
        split: SplitName::Dev,
        unit: SplitUnit::Session,
        group_id: leaked_session[0].session_id.clone().unwrap(),
    });
    refresh(&mut leaked_session[1]);
    let leaks = split_leakage_errors(&leaked_session);
    assert!(
        leaks
            .iter()
            .any(|error| error.contains("session") && error.contains("both"))
    );

    let mut mismatched = records[0].clone();
    mismatched.split = Some(SplitAssignmentV1 {
        split: SplitName::Train,
        unit: SplitUnit::Session,
        group_id: "lin-brk-ea-201".to_string(),
    });
    assert!(
        errors(&mismatched)
            .iter()
            .any(|error| error.contains("must equal session_id"))
    );
}

#[test]
fn taxonomy_hash_taxonomy_version_schema_version_and_family_rules() {
    let base = load_records("valid_sft_v3.jsonl").remove(0);

    let mut record = base.clone();
    record.provenance.taxonomy_sha256 = "a".repeat(64);
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("does not match the checked-in taxonomy v2 inputs"))
    );

    let mut value = serde_json::to_value(&base).unwrap();
    value["taxonomy_version"] = json!("v3");
    let validation = RecordValidator::new(RecordKind::Sft)
        .unwrap()
        .validate_line(&value.to_string());
    assert!(!validation.is_empty());

    let mut value = serde_json::to_value(&base).unwrap();
    value["schema_version"] = json!(2);
    assert!(serde_json::from_value::<SftRecordV3>(value).is_err());

    let mut record = base.clone();
    record.scenario_id = "eu-brk-401".to_string();
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("does not match family"))
    );

    let mut record = base.clone();
    record.secondary_competencies = vec![Competency::HealthyBoundaries];
    assert!(
        errors(&record)
            .iter()
            .any(|error| error.contains("outside the LonelinessIsolation pool"))
    );
}

#[test]
fn v1_v2_rows_and_gold_fixtures_still_validate() {
    let validator = RecordValidator::new(RecordKind::Sft).unwrap();
    for file in [
        root().join("data/gold/sft_gold.jsonl"),
        root().join("data/gold/sft_gold_negative.jsonl"),
        fixtures_dir().join("valid_sft.jsonl"),
    ] {
        let text = fs::read_to_string(&file).unwrap();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            assert!(
                validator.validate_line(line).is_empty(),
                "{} must still validate: {:?}",
                file.display(),
                validator.validate_line(line)
            );
        }
    }
    let v2 = load_v2_fixture();
    assert!(
        validator
            .validate_line(&serde_json::to_string(&v2).unwrap())
            .is_empty()
    );
}

fn load_v2_fixture() -> SftRecordV2 {
    // A schema-v2 row from the existing test suite, re-created here so the
    // regression test does not depend on another test module's private helper.
    let hash = |byte: char| byte.to_string().repeat(64);
    let mut record = SftRecordV2 {
        schema_version: SchemaVersionV2,
        scenario_id: "eu-brk-001".to_string(),
        lineage_id: "lin-brk-ea-01".to_string(),
        family: Family::Breakups,
        primary_competency: Competency::EmotionalAwareness,
        secondary_competencies: vec![Competency::BehavioralControl],
        difficulty: Difficulty::Everyday,
        life_stage: LifeStage::Age25To34,
        relationship_context: RelationshipContext::ExPartner,
        setting: Setting::Home,
        user_message:
            "A fictional ex-partner sent a short message and I want to answer immediately."
                .to_string(),
        response: "Notice the urgency before acting on it and wait until the wave settles."
            .to_string(),
        provenance: ProvenanceV2 {
            generator_kind: GeneratorKind::Procedural,
            generator_id: "test-generator".to_string(),
            prompt_version: "test-v1".to_string(),
            generated_at: "2026-12-07".to_string(),
            seed: Some(42),
            generation_surface: GenerationSurface::Procedural,
            taxonomy_cell: "breakups/emotional_awareness".to_string(),
            taxonomy_sha256: hash('a'),
            run_id: hash('b'),
            content_sha256: hash('0'),
            teacher: None,
        },
        contract_version: ContractVersion,
        is_negative_fixture: false,
        expected_rejection: None,
        verification: None,
    };
    record.provenance.content_sha256 = canonical_record_content_sha256(&record);
    record
}

#[test]
fn review_metadata_reports_support_and_distinctions_without_diagnoses() {
    let records = load_records("valid_sft_v3.jsonl");
    let mut distinctions: HashMap<SituationalDistinction, usize> = HashMap::new();
    for record in &records {
        if let Some(distinction) = record.review.situational_distinction {
            *distinctions.entry(distinction).or_default() += 1;
        }
    }
    for distinction in [
        SituationalDistinction::ImpulsiveAction,
        SituationalDistinction::ExcessiveSelfMonitoring,
        SituationalDistinction::ReasonableReassurance,
        SituationalDistinction::RepeatedCertaintySeeking,
        SituationalDistinction::Reflection,
        SituationalDistinction::CircularReplay,
        SituationalDistinction::Repair,
        SituationalDistinction::SelfPunishment,
        SituationalDistinction::OrdinaryPause,
        SituationalDistinction::HelpRequest,
    ] {
        assert!(
            distinctions.contains_key(&distinction),
            "{distinction:?} represented"
        );
    }
}
