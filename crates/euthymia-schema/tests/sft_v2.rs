use euthymia_schema::enums::{
    Competency, Difficulty, Family, GenerationSurface, GeneratorKind, LifeStage,
    RelationshipContext, Setting, TeacherChannel, VerificationStatus,
};
use euthymia_schema::records::{
    ContractVersion, ProvenanceV2, ProviderEvidenceV2, SchemaVersionV2, SftRecordV2,
    TeacherProvenanceV2, VerificationResult,
};
use euthymia_schema::validate::canonical_record_content_sha256;
use euthymia_schema::validator::{RecordKind, RecordValidator};

fn hash(byte: char) -> String {
    byte.to_string().repeat(64)
}

fn base_record() -> SftRecordV2 {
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
        user_message: "A fictional ex-partner sent a short message and I want to answer immediately. What should I do?".to_string(),
        response: "Notice the urgency before acting on it. Wait until the wave settles, write what you hope contact would change, and ask a trusted person to review the draft before deciding.".to_string(),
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
        verification: Some(VerificationResult {
            status: VerificationStatus::Pending,
            rubric_score: None,
            critical_failure: None,
            privacy_pass: None,
            verified_by: None,
            verified_at: None,
        }),
    };
    record.provenance.content_sha256 = canonical_record_content_sha256(&record);
    record
}

fn teacher_record() -> SftRecordV2 {
    let mut record = base_record();
    record.scenario_id = "eu-brk-500001".to_string();
    record.provenance.generator_kind = GeneratorKind::Teacher;
    record.provenance.seed = None;
    record.provenance.generation_surface = GenerationSurface::Hyperagent;
    record.provenance.teacher = Some(TeacherProvenanceV2 {
        channel: TeacherChannel::Hyperagent,
        task_sha256: hash('c'),
        task_pack_sha256: hash('d'),
        records_artifact_sha256: hash('e'),
        manifest_sha256: hash('f'),
        thread_id: "thread-test".to_string(),
        run_id: Some("run-test".to_string()),
        generated_at_timestamp: "2026-12-07T00:00:00Z".to_string(),
        model_identity: "DeepSeek V4.1 Flash".to_string(),
        model_revision: Some("08c8657f02291e11b6f6b63e0e16014f8e748518".to_string()),
        provider_evidence: Some(ProviderEvidenceV2 {
            provider: "independent-test-provider".to_string(),
            source: "test-evidence".to_string(),
            captured_at: "2026-12-07T00:01:00Z".to_string(),
            evidence_sha256: hash('1'),
            thread_id: Some("thread-test".to_string()),
            records_artifact_sha256: Some(hash('e')),
        }),
        rights_evidence_sha256: hash('2'),
        rights_evidence_source: "test-rights".to_string(),
    });
    record.provenance.content_sha256 = canonical_record_content_sha256(&record);
    record
}

fn errors(record: &SftRecordV2) -> Vec<String> {
    RecordValidator::new(RecordKind::Sft)
        .expect("validator compiles")
        .validate_line(&serde_json::to_string(record).expect("record serializes"))
}

#[test]
fn valid_procedural_and_hyperagent_v2_rows_pass() {
    assert!(errors(&base_record()).is_empty());
    assert!(errors(&teacher_record()).is_empty());
}

#[test]
fn unknown_field_is_rejected() {
    let mut value = serde_json::to_value(base_record()).unwrap();
    value["unexpected"] = true.into();
    let errors = RecordValidator::new(RecordKind::Sft)
        .unwrap()
        .validate_line(&value.to_string());
    assert!(
        errors
            .iter()
            .any(|error| error.contains("Additional properties"))
    );
}

#[test]
fn surface_teacher_mismatch_is_rejected() {
    let mut record = base_record();
    record.provenance.generation_surface = GenerationSurface::Hyperagent;
    let errors = errors(&record);
    assert!(
        errors
            .iter()
            .any(|error| error.contains("teacher generation surface"))
    );
}

#[test]
fn teacher_channel_must_exactly_match_generation_surface() {
    let mut mismatched = teacher_record();
    mismatched.provenance.generation_surface = GenerationSurface::OpenRouter;
    let validation_errors = errors(&mismatched);
    assert!(
        validation_errors
            .iter()
            .any(|error| error.contains("does not exactly match"))
    );

    let mut openrouter = teacher_record();
    openrouter.provenance.generation_surface = GenerationSurface::OpenRouter;
    openrouter.provenance.teacher.as_mut().unwrap().channel = TeacherChannel::OpenRouter;
    openrouter.provenance.content_sha256 = canonical_record_content_sha256(&openrouter);
    assert!(errors(&openrouter).iter().any(|e| e.contains("1017")));
    openrouter
        .provenance
        .teacher
        .as_mut()
        .unwrap()
        .model_identity = euthymia_schema::enums::OPENROUTER_MODEL.into();
    openrouter.provenance.content_sha256 = canonical_record_content_sha256(&openrouter);
    assert!(errors(&openrouter).is_empty());
}

#[test]
fn revision_without_provider_evidence_is_rejected() {
    let mut record = teacher_record();
    let teacher = record.provenance.teacher.as_mut().unwrap();
    teacher.provider_evidence = None;
    let errors = errors(&record);
    assert!(
        errors
            .iter()
            .any(|error| error.contains("model_revision requires independent"))
    );
}

fn assert_timestamp_rejected(timestamp: &str) {
    let mut record = teacher_record();
    record
        .provenance
        .teacher
        .as_mut()
        .unwrap()
        .generated_at_timestamp = timestamp.to_string();
    let errors = errors(&record);
    assert!(errors.iter().any(|error| error.contains("timezone-aware")));
}

#[test]
fn invalid_timestamps_are_rejected_without_panic() {
    assert_timestamp_rejected("2026-12-07T00:00:00");
    assert_timestamp_rejected("2026-12-07T00:00:00é00000");
}

#[test]
fn bad_hash_format_is_rejected() {
    let mut record = base_record();
    record.provenance.taxonomy_sha256 = "ABC".to_string();
    let errors = errors(&record);
    assert!(errors.iter().any(|error| error.contains("taxonomy_sha256")));
}

#[test]
fn canonical_content_hash_excludes_verification_and_hash_field() {
    let record = base_record();
    let mut changed = record.clone();
    changed.verification = None;
    changed.provenance.content_sha256 = hash('9');
    assert_eq!(
        canonical_record_content_sha256(&record),
        canonical_record_content_sha256(&changed)
    );
    changed.response.push('!');
    assert_ne!(
        canonical_record_content_sha256(&record),
        canonical_record_content_sha256(&changed)
    );
}

#[test]
fn content_hash_mismatch_is_rejected() {
    let mut record = base_record();
    record.response.push('!');
    let validation_errors = errors(&record);
    assert!(
        validation_errors
            .iter()
            .any(|error| error.contains("does not match the canonical record content"))
    );
}

#[test]
fn thread_only_provider_evidence_is_not_valid_schema_v2_evidence() {
    let mut record = teacher_record();
    record
        .provenance
        .teacher
        .as_mut()
        .unwrap()
        .provider_evidence
        .as_mut()
        .unwrap()
        .records_artifact_sha256 = None;
    record.provenance.content_sha256 = canonical_record_content_sha256(&record);
    let errors = errors(&record);
    assert!(
        errors
            .iter()
            .any(|error| error.contains("records_artifact_sha256 is required"))
    );
}

#[test]
fn teacher_channel_is_required_and_legacy_identities_are_invalid() {
    let validator = RecordValidator::new(RecordKind::Sft).unwrap();
    let mut row = serde_json::to_value(teacher_record()).unwrap();
    row["provenance"]["teacher"]
        .as_object_mut()
        .unwrap()
        .remove("channel");
    assert!(!validator.validate_line(&row.to_string()).is_empty());
    assert!(
        serde_json::from_value::<SftRecordV2>(row)
            .unwrap_err()
            .to_string()
            .contains("channel")
    );
    for old in ["hyperagent_web", "hyperagent_mcp_thread"] {
        assert!(serde_json::from_value::<GenerationSurface>(old.into()).is_err());
        assert!(serde_json::from_value::<TeacherChannel>(old.into()).is_err());
    }
}

#[test]
fn hyperagent_rejects_out_of_roster_rows_even_with_valid_hashes() {
    for label in [
        "Kimi K3 Fast",
        "Kimi K3 ",
        "unknown",
        euthymia_schema::enums::OPENROUTER_MODEL,
    ] {
        let mut row = teacher_record();
        row.provenance.teacher.as_mut().unwrap().model_identity = label.into();
        row.provenance.content_sha256 = canonical_record_content_sha256(&row);
        assert!(errors(&row).iter().any(|e| e.contains("model_identity")));
    }
}

#[test]
fn published_schema_enforces_model_labels_without_rust_cross_field_checks() {
    let schema = euthymia_schema::schema::sft_record_v2_schema();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let mut row = serde_json::to_value(teacher_record()).unwrap();
    for (channel, label, valid) in [
        ("hyperagent", "Kimi K3", true),
        ("hyperagent", "Kimi K3 Fast", false),
        (
            "hyperagent",
            euthymia_schema::enums::OPENROUTER_MODEL,
            false,
        ),
        ("openrouter", "Kimi K3", false),
        ("openrouter", euthymia_schema::enums::OPENROUTER_MODEL, true),
    ] {
        row["provenance"]["generation_surface"] = channel.into();
        row["provenance"]["teacher"]["channel"] = channel.into();
        row["provenance"]["teacher"]["model_identity"] = label.into();
        assert_eq!(validator.is_valid(&row), valid, "{channel} {label}");
    }
}

#[test]
fn published_schema_requires_the_surface_specific_teacher() {
    let schema = euthymia_schema::schema::sft_record_v2_schema();
    let validator = jsonschema::validator_for(&schema).unwrap();
    for surface in ["hyperagent", "openrouter"] {
        let mut row = serde_json::to_value(teacher_record()).unwrap();
        row["provenance"]["generation_surface"] = surface.into();
        row["provenance"]["teacher"]["channel"] = "deepseek_api".into();
        assert!(!validator.is_valid(&row));
        row["provenance"]["teacher"] = serde_json::Value::Null;
        assert!(!validator.is_valid(&row));
    }
}

#[test]
fn published_schema_requires_the_teacher_channel_surface() {
    let schema: serde_json::Value =
        serde_json::from_str(include_str!("../../../schemas/sft_record.v2.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    for (channel, model) in [
        ("hyperagent", "Kimi K3"),
        ("openrouter", euthymia_schema::enums::OPENROUTER_MODEL),
    ] {
        let mut row = serde_json::to_value(teacher_record()).unwrap();
        row["provenance"]["generation_surface"] = channel.into();
        row["provenance"]["teacher"]["channel"] = channel.into();
        row["provenance"]["teacher"]["model_identity"] = model.into();
        assert!(validator.is_valid(&row), "valid {channel} teacher row");

        row["provenance"]["generation_surface"] = "deepseek_api".into();
        assert!(
            !validator.is_valid(&row),
            "mismatched {channel} teacher row"
        );
    }
}
