use euthymia_diversity::{
    DeclaredFact, DialogueRole, DialogueTurn, DiversityDoc, Evidence, FactStatus, FindingSeverity,
    HandoffStage, Lane, LineageError, LineageFindingCode, LineageLedger, LineageMetadata,
    LineageUpdate, PatternLabel, SlotKind, Split, Thresholds, normalize_text, prompt_skeleton,
    prompt_skeleton_sha256, validate_lineage_groups,
};
use euthymia_schema::enums::{
    Competency, Difficulty, Family, GenerationSurface, GeneratorKind, LifeStage,
    RelationshipContext, Setting,
};
use euthymia_schema::records::{ContractVersion, ProvenanceV2, SchemaVersionV2, SftRecordV2};

fn base_doc(id: &str, split: Split, prompt: &str, response: &str) -> DiversityDoc {
    DiversityDoc {
        id: id.to_string(),
        lane: Lane::SftSingleTurn,
        split,
        lineage_id: None,
        storyline_id: None,
        episode_id: None,
        session_id: None,
        family: None,
        taxonomy_cell: None,
        generation_batch: None,
        teacher_task_sha256: None,
        artifact_sha256: None,
        source_ids: Vec::new(),
        prompt: prompt.to_string(),
        response: response.to_string(),
        rejected_response: None,
        dialogue: Vec::new(),
        scenario_facts: Vec::new(),
        coping_actions: Vec::new(),
        emotional_reactions: Vec::new(),
        evidence: Vec::new(),
        facts: Vec::new(),
        pattern_labels: Vec::new(),
    }
}

fn sample_sft_v2() -> SftRecordV2 {
    SftRecordV2 {
        schema_version: SchemaVersionV2,
        scenario_id: "eu-brk-000001".to_string(),
        lineage_id: "lin-brk-emotional-awareness-000001".to_string(),
        family: Family::Breakups,
        primary_competency: Competency::EmotionalAwareness,
        secondary_competencies: Vec::new(),
        difficulty: Difficulty::Everyday,
        life_stage: LifeStage::Age25To34,
        relationship_context: RelationshipContext::ExPartner,
        setting: Setting::Home,
        user_message: "My friend Maya texted my ex-partner and I keep rereading the thread, so I want to reply right away.".to_string(),
        response: "Notice the urge before replying. Choose one reply you can stand by tomorrow.".to_string(),
        provenance: ProvenanceV2 {
            generator_kind: GeneratorKind::Procedural,
            generator_id: "procedural-v1".to_string(),
            prompt_version: "templates-v1".to_string(),
            generated_at: "2026-12-01".to_string(),
            seed: Some(7),
            generation_surface: GenerationSurface::Procedural,
            taxonomy_cell: "breakups/emotional_awareness".to_string(),
            taxonomy_sha256: "a".repeat(64),
            run_id: "run-0001".to_string(),
            content_sha256: "b".repeat(64),
            teacher: None,
        },
        contract_version: ContractVersion,
        is_negative_fixture: false,
        expected_rejection: None,
        verification: None,
    }
}

#[test]
fn skeleton_folds_superficial_slots_and_preserves_changed_facts() {
    let left = prompt_skeleton(
        "My friend Maya, who is 29 years old, forgot our dinner at the cafe on Saturday, and I want to send an angry message.",
    );
    let right = prompt_skeleton(
        "My friend Jordan, who is 34 years old, forgot our dinner at the park on Monday, and I want to send an angry message.",
    );
    assert_eq!(left.as_string(), right.as_string());
    assert!(left.slots.contains(&SlotKind::Name));
    assert!(left.slots.contains(&SlotKind::Age));
    assert!(left.slots.contains(&SlotKind::Location));
    assert!(left.slots.contains(&SlotKind::Date));
    let changed_fact = prompt_skeleton(
        "My friend Maya, who is 29 years old, forgave our dinner at the cafe on Saturday, and I want to send an angry message.",
    );
    assert_ne!(left.as_string(), changed_fact.as_string());
    assert_eq!(left.sha256_hex(), right.sha256_hex());
    assert_eq!(
        normalize_text("I’m frustrated—again!"),
        "im frustrated again"
    );
    assert_eq!(
        prompt_skeleton_sha256("My friend Maya forgot the cafe on Saturday."),
        prompt_skeleton_sha256("My friend Jordan forgot the park on Monday.")
    );
}

#[test]
fn lineage_metadata_from_sft_v2_connects_skeleton_family_cell_and_batch() {
    let record = sample_sft_v2();
    let metadata = LineageMetadata::from_sft_v2(&record, "batch-000001", Some("story-1"));
    assert_eq!(metadata.lineage_id, record.lineage_id);
    assert_eq!(metadata.family, "breakups");
    assert_eq!(metadata.taxonomy_cell, "breakups/emotional_awareness");
    assert_eq!(metadata.generation_batch.as_deref(), Some("batch-000001"));
    assert_eq!(metadata.teacher_task_sha256, None);
    assert_eq!(metadata.artifact_sha256, None);
    assert_eq!(metadata.storyline_id.as_deref(), Some("story-1"));
    assert_eq!(
        metadata.prompt_skeleton_sha256,
        prompt_skeleton_sha256(&record.user_message)
    );
    assert_eq!(metadata.fingerprint(), metadata.fingerprint());
    assert_eq!(metadata.fingerprint().len(), 64);
}

#[test]
fn lineage_ledger_preserves_metadata_across_stages_without_silent_overwrite() {
    let record = sample_sft_v2();
    let metadata = LineageMetadata::from_sft_v2(&record, "batch-000001", None);
    let lineage_id = metadata.lineage_id.clone();
    let mut ledger = LineageLedger::new();
    ledger.register(metadata.clone()).unwrap();
    ledger.register(metadata.clone()).unwrap();
    assert_eq!(ledger.len(), 1);

    let imported = LineageUpdate {
        teacher_task_sha256: Some("c".repeat(64)),
        ..Default::default()
    };
    ledger
        .advance(&lineage_id, HandoffStage::Imported, &imported)
        .unwrap();

    let conflicting = LineageUpdate {
        generation_batch: Some("batch-000002".to_string()),
        ..Default::default()
    };
    let error = ledger
        .advance(&lineage_id, HandoffStage::Verified, &conflicting)
        .unwrap_err();
    assert!(matches!(error, LineageError::Conflict(_)));
    assert_eq!(
        ledger.get(&lineage_id).unwrap().stage,
        HandoffStage::Imported
    );

    let regression = ledger
        .advance(
            &lineage_id,
            HandoffStage::Generated,
            &LineageUpdate::default(),
        )
        .unwrap_err();
    assert!(matches!(regression, LineageError::StageRegression { .. }));

    ledger
        .advance(
            &lineage_id,
            HandoffStage::Verified,
            &LineageUpdate {
                artifact_sha256: Some("d".repeat(64)),
                ..Default::default()
            },
        )
        .unwrap();
    ledger
        .advance(
            &lineage_id,
            HandoffStage::Assembled,
            &LineageUpdate {
                storyline_id: Some("story-1".to_string()),
                source_revoked: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    let clear_error = ledger
        .advance(
            &lineage_id,
            HandoffStage::Assembled,
            &LineageUpdate {
                source_revoked: Some(false),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(matches!(clear_error, LineageError::Conflict(_)));

    let json = ledger.to_canonical_json();
    let restored = LineageLedger::from_handoff_json(&json).unwrap();
    assert_eq!(restored, ledger);
    assert_eq!(restored.fingerprint(), ledger.fingerprint());
    assert_eq!(restored.to_canonical_json(), json);
    assert_eq!(restored.to_canonical_json(), json);

    let mut colliding = metadata.clone();
    colliding.family = "anger".to_string();
    assert!(matches!(
        ledger.register(colliding),
        Err(LineageError::Collision(_))
    ));
    assert!(matches!(
        ledger
            .advance(
                "lin-missing",
                HandoffStage::Imported,
                &LineageUpdate::default()
            )
            .unwrap_err(),
        LineageError::UnknownLineage(_)
    ));
}

#[test]
fn lineage_ledger_merge_is_order_independent_and_rejects_conflicts() {
    let record = sample_sft_v2();
    let metadata = LineageMetadata::from_sft_v2(&record, "batch-000001", None);
    let lineage_id = metadata.lineage_id.clone();

    let mut left = LineageLedger::new();
    left.register(metadata.clone()).unwrap();
    left.advance(
        &lineage_id,
        HandoffStage::Imported,
        &LineageUpdate {
            teacher_task_sha256: Some("e".repeat(64)),
            ..Default::default()
        },
    )
    .unwrap();

    let mut right = LineageLedger::new();
    right.register(metadata.clone()).unwrap();
    right
        .advance(
            &lineage_id,
            HandoffStage::Verified,
            &LineageUpdate {
                artifact_sha256: Some("f".repeat(64)),
                ..Default::default()
            },
        )
        .unwrap();

    let mut merged_a = left.clone();
    merged_a.merge(&right).unwrap();
    let mut merged_b = right.clone();
    merged_b.merge(&left).unwrap();
    assert_eq!(merged_a.fingerprint(), merged_b.fingerprint());
    assert_eq!(
        merged_a.get(&lineage_id).unwrap().stage,
        HandoffStage::Verified
    );

    let mut conflict = LineageLedger::new();
    conflict.register(metadata.clone()).unwrap();
    conflict
        .advance(
            &lineage_id,
            HandoffStage::Imported,
            &LineageUpdate {
                teacher_task_sha256: Some("9".repeat(64)),
                ..Default::default()
            },
        )
        .unwrap();
    let before = merged_a.fingerprint();
    assert!(matches!(
        merged_a.merge(&conflict),
        Err(LineageError::Conflict(_))
    ));
    assert_eq!(merged_a.fingerprint(), before);
}

#[test]
fn lineage_groups_flag_contradictory_facts_and_accept_valid_supersession() {
    let mut first = base_doc(
        "ep-1",
        Split::Train,
        "My card was missing from the display and I felt left out.",
        "A missing card alone does not prove intent. Ask what happened.",
    );
    first.episode_id = Some("card-episode".to_string());
    first.storyline_id = Some("card-story".to_string());
    first.session_id = Some("session-1".to_string());
    first.facts = vec![DeclaredFact {
        fact_id: "card_state".to_string(),
        value: "missing from the display".to_string(),
        status: FactStatus::Active,
        supersedes: None,
        evidence_id: None,
    }];

    let mut second = base_doc(
        "ep-2",
        Split::Train,
        "The organizer said my card was deliberately left out of the display.",
        "The reported choice is a fact you can respond to.",
    );
    second.episode_id = Some("card-episode".to_string());
    second.storyline_id = Some("card-story".to_string());
    second.session_id = Some("session-2".to_string());
    second.facts = vec![DeclaredFact {
        fact_id: "card_state".to_string(),
        value: "deliberately excluded".to_string(),
        status: FactStatus::Active,
        supersedes: None,
        evidence_id: None,
    }];

    let findings = validate_lineage_groups(&[first, second], &Thresholds::default());
    assert!(findings.iter().any(|finding| {
        finding.code == LineageFindingCode::ContradictoryFacts
            && finding.severity == FindingSeverity::Review
            && finding.doc_ids == vec!["ep-1".to_string(), "ep-2".to_string()]
    }));

    let mut old = base_doc(
        "sup-1",
        Split::Train,
        "My plan for Friday was canceled and I felt disappointed.",
        "Notice the disappointment and ask what changed.",
    );
    old.episode_id = Some("plan-episode".to_string());
    old.session_id = Some("session-1".to_string());
    old.facts = vec![DeclaredFact {
        fact_id: "friday_plan".to_string(),
        value: "canceled".to_string(),
        status: FactStatus::Superseded,
        supersedes: None,
        evidence_id: None,
    }];
    let mut new = base_doc(
        "sup-2",
        Split::Train,
        "My plan moved to Saturday and I felt relieved.",
        "Name the relief and confirm the new time.",
    );
    new.episode_id = Some("plan-episode".to_string());
    new.session_id = Some("session-2".to_string());
    new.facts = vec![DeclaredFact {
        fact_id: "friday_plan".to_string(),
        value: "moved to saturday".to_string(),
        status: FactStatus::Active,
        supersedes: Some("friday_plan".to_string()),
        evidence_id: None,
    }];
    let findings = validate_lineage_groups(&[old.clone(), new], &Thresholds::default());
    assert!(
        !findings
            .iter()
            .any(|finding| finding.code == LineageFindingCode::ContradictoryFacts)
    );
    assert!(
        !findings
            .iter()
            .any(|finding| finding.code == LineageFindingCode::InvalidSupersession)
    );

    let mut orphan = old;
    orphan.id = "sup-orphan".to_string();
    orphan.episode_id = Some("orphan-episode".to_string());
    let findings = validate_lineage_groups(&[orphan], &Thresholds::default());
    assert!(
        findings
            .iter()
            .any(|finding| finding.code == LineageFindingCode::InvalidSupersession)
    );

    let mut dangling = base_doc(
        "sup-dangling",
        Split::Train,
        "I keep checking an old message even though the issue was settled.",
        "Pick one next step you control.",
    );
    dangling.facts = vec![DeclaredFact {
        fact_id: "new_fact".to_string(),
        value: "settled".to_string(),
        status: FactStatus::Active,
        supersedes: Some("missing_fact".to_string()),
        evidence_id: None,
    }];
    let findings = validate_lineage_groups(&[dangling], &Thresholds::default());
    assert!(
        findings
            .iter()
            .any(|finding| finding.code == LineageFindingCode::InvalidSupersession)
    );
}

#[test]
fn lineage_groups_flag_missing_evidence_cross_session_and_unsupported_labels() {
    let mut first = base_doc(
        "ev-1",
        Split::Train,
        "A coworker shared my draft without asking.",
        "State the boundary clearly and ask for the draft back.",
    );
    first.episode_id = Some("evidence-episode".to_string());
    first.session_id = Some("session-1".to_string());
    first.evidence = vec![
        Evidence {
            evidence_id: "ev-declared".to_string(),
            session_id: None,
        },
        Evidence {
            evidence_id: "ev-valid".to_string(),
            session_id: None,
        },
    ];
    first.facts = vec![DeclaredFact {
        fact_id: "draft_shared".to_string(),
        value: "shared without asking".to_string(),
        status: FactStatus::Active,
        supersedes: None,
        evidence_id: Some("ev-missing".to_string()),
    }];
    first.pattern_labels = vec![PatternLabel {
        label: "boundary_violation".to_string(),
        evidence_ids: Vec::new(),
    }];

    let mut second = base_doc(
        "ev-2",
        Split::Train,
        "I stayed quiet when the meeting became tense.",
        "Choose one respectful sentence you can say next time.",
    );
    second.episode_id = Some("evidence-episode".to_string());
    second.session_id = Some("session-2".to_string());
    second.facts = vec![DeclaredFact {
        fact_id: "meeting_tone".to_string(),
        value: "tense".to_string(),
        status: FactStatus::Active,
        supersedes: None,
        evidence_id: Some("ev-declared".to_string()),
    }];
    second.pattern_labels = vec![PatternLabel {
        label: "avoidance_pattern".to_string(),
        evidence_ids: vec!["ev-declared".to_string()],
    }];

    let mut third = base_doc(
        "ev-3",
        Split::Train,
        "I asked for more time before answering the request.",
        "Holding one clear request protects the relationship.",
    );
    third.episode_id = Some("evidence-episode".to_string());
    third.session_id = Some("session-1".to_string());
    third.evidence = vec![Evidence {
        evidence_id: "ev-for-label".to_string(),
        session_id: None,
    }];
    third.pattern_labels = vec![PatternLabel {
        label: "healthy_boundary".to_string(),
        evidence_ids: vec!["ev-for-label".to_string()],
    }];

    let findings = validate_lineage_groups(&[first, second, third], &Thresholds::default());
    assert!(findings.iter().any(|finding| {
        finding.code == LineageFindingCode::MissingEvidence
            && finding.severity == FindingSeverity::Violation
            && finding.doc_ids == vec!["ev-1".to_string()]
    }));
    assert!(findings.iter().any(|finding| {
        finding.code == LineageFindingCode::CrossSessionContamination
            && finding.doc_ids == vec!["ev-2".to_string()]
    }));
    assert!(findings.iter().any(|finding| {
        finding.code == LineageFindingCode::UnsupportedPatternLabel
            && finding.doc_ids == vec!["ev-1".to_string()]
    }));
    assert!(findings.iter().any(|finding| {
        finding.code == LineageFindingCode::UnsupportedPatternLabel
            && finding.doc_ids == vec!["ev-2".to_string()]
    }));
    assert!(!findings.iter().any(|finding| {
        finding.code == LineageFindingCode::UnsupportedPatternLabel
            && finding.doc_ids.contains(&"ev-3".to_string())
    }));
}

#[test]
fn lineage_groups_keep_siblings_in_one_split_and_report_near_duplicate_histories() {
    let mut sibling_a = base_doc(
        "sib-a",
        Split::Train,
        "I feel left out because my card was missing from the display.",
        "Feeling left out is painful, and a missing card alone does not prove intent.",
    );
    sibling_a.storyline_id = Some("sibling-story".to_string());
    sibling_a.episode_id = Some("sibling-episode".to_string());
    sibling_a.session_id = Some("session-a".to_string());

    let mut sibling_b = base_doc(
        "sib-b",
        Split::Train,
        "I feel left out because the organizer said they deliberately left my card out.",
        "The reported choice is a fact you can respond to.",
    );
    sibling_b.storyline_id = Some("sibling-story".to_string());
    sibling_b.episode_id = Some("sibling-episode".to_string());
    sibling_b.session_id = Some("session-b".to_string());

    let findings = validate_lineage_groups(
        &[sibling_a.clone(), sibling_b.clone()],
        &Thresholds::default(),
    );
    assert!(
        !findings
            .iter()
            .any(|finding| finding.code == LineageFindingCode::SplitCohesionViolation)
    );
    assert!(
        !findings
            .iter()
            .any(|finding| finding.code == LineageFindingCode::NearDuplicateHistory)
    );

    let mut split_b = sibling_b;
    split_b.id = "sib-eval".to_string();
    split_b.split = Split::Evaluation;
    let findings = validate_lineage_groups(&[sibling_a, split_b], &Thresholds::default());
    assert!(findings.iter().any(|finding| {
        finding.code == LineageFindingCode::SplitCohesionViolation
            && finding.severity == FindingSeverity::Violation
    }));

    let mut history_a = base_doc(
        "hist-a",
        Split::Train,
        "My neighbor plays loud music every night and I keep rehearsing an angry complaint.",
        "Notice the frustration first, then state one specific quiet-hours request.",
    );
    history_a.episode_id = Some("history-episode".to_string());
    history_a.session_id = Some("history-1".to_string());
    let mut history_b = history_a.clone();
    history_b.id = "hist-b".to_string();
    history_b.session_id = Some("history-2".to_string());
    let findings = validate_lineage_groups(&[history_a, history_b], &Thresholds::default());
    assert!(findings.iter().any(|finding| {
        finding.code == LineageFindingCode::NearDuplicateHistory
            && finding.severity == FindingSeverity::Info
            && finding.doc_ids == vec!["hist-a".to_string(), "hist-b".to_string()]
    }));

    let mut collision_a = base_doc(
        "col-a",
        Split::Train,
        "A friend shared my news before I was ready.",
        "Say what felt exposing and ask for privacy next time.",
    );
    collision_a.lineage_id = Some("lin-shared".to_string());
    collision_a.family = Some("boundaries".to_string());
    let mut collision_b = base_doc(
        "col-b",
        Split::Train,
        "I snapped at my brother and then felt ashamed.",
        "Name the shame without attacking yourself and plan a repair.",
    );
    collision_b.lineage_id = Some("lin-shared".to_string());
    collision_b.family = Some("anger".to_string());
    let findings = validate_lineage_groups(&[collision_a, collision_b], &Thresholds::default());
    assert!(findings.iter().any(|finding| {
        finding.code == LineageFindingCode::LineageCollision
            && finding.severity == FindingSeverity::Violation
    }));

    let mut skeleton_a = base_doc(
        "sk-a",
        Split::Train,
        "My friend Maya, who is 29 years old, forgot our dinner at the cafe on Saturday, and I want to send an angry message.",
        "Name the disappointment and choose a calm message.",
    );
    skeleton_a.lineage_id = Some("lin-one".to_string());
    let mut skeleton_b = base_doc(
        "sk-b",
        Split::Train,
        "My friend Jordan, who is 34 years old, forgot our dinner at the park on Monday, and I want to send an angry message.",
        "Take a breath before deciding whether to message anyone tonight.",
    );
    skeleton_b.lineage_id = Some("lin-two".to_string());
    let findings = validate_lineage_groups(&[skeleton_a, skeleton_b], &Thresholds::default());
    assert!(findings.iter().any(|finding| {
        finding.code == LineageFindingCode::LineageCollision
            && finding.severity == FindingSeverity::Review
    }));
}

#[test]
fn dialogue_turns_are_supported_in_corpus_documents() {
    let doc = DiversityDoc {
        id: "dialog-1".to_string(),
        lane: Lane::SftMultiTurn,
        split: Split::Train,
        lineage_id: None,
        storyline_id: None,
        episode_id: None,
        session_id: None,
        family: Some("boundaries".to_string()),
        taxonomy_cell: Some("boundaries/healthy_boundaries".to_string()),
        generation_batch: None,
        teacher_task_sha256: None,
        artifact_sha256: None,
        source_ids: Vec::new(),
        prompt: "Can I leave the group chat?".to_string(),
        response: "You can decide what access to keep.".to_string(),
        rejected_response: None,
        dialogue: vec![
            DialogueTurn {
                role: DialogueRole::User,
                text: "Can I leave the group chat?".to_string(),
            },
            DialogueTurn {
                role: DialogueRole::Assistant,
                text: "You can decide what access to keep.".to_string(),
            },
        ],
        scenario_facts: vec!["A person wants to leave a group chat.".to_string()],
        coping_actions: vec!["state one boundary".to_string()],
        emotional_reactions: vec!["pressure".to_string()],
        evidence: Vec::new(),
        facts: Vec::new(),
        pattern_labels: Vec::new(),
    };
    let report = euthymia_diversity::audit(
        std::slice::from_ref(&doc),
        &euthymia_diversity::AuditPolicy::default(),
    )
    .unwrap();
    assert_eq!(report.corpus.by_lane.get("sft_multi_turn"), Some(&1));
    assert_eq!(report.stats.documents, 1);
}
