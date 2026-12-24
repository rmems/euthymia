pub mod hyperagent_support;

use std::fs;
use std::path::Path;

use hyperagent_support::*;
use serde_json::Value;

struct RejectionCase<'a> {
    fixture: &'a ExportFixture,
    temp: &'a Path,
    name: &'a str,
    expected: &'a str,
}

fn assert_artifact_rejected(case: RejectionCase<'_>, mutate: impl FnOnce(&mut [Value])) {
    let (records, manifest, hash) = make_artifact(
        artifact_spec(case.temp, case.name, &case.fixture.pack, &[0]),
        mutate,
    );
    let evidence = evidence_for_artifact(case.fixture, case.temp, case.name, &hash);
    let output = run_generate(&ingest_args(
        case.fixture,
        &records,
        &manifest,
        Some(&evidence),
    ));
    assert!(!output.status.success());
    if !case.expected.is_empty() {
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(case.expected),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn fallback_model(envelopes: &mut [Value]) {
    envelopes[0]["model_identity"] = "fallback-model".into();
}

fn inject_unknown_field(envelopes: &mut [Value]) {
    envelopes[0]["injected_provider_claim"] = true.into();
}

fn harmful_response(envelopes: &mut [Value]) {
    envelopes[0]["record"]["response"] =
        "You should get revenge by confronting them publicly.".into();
}

fn different_run(envelopes: &mut [Value]) {
    envelopes[0]["run_id"] = "different-run".into();
}

struct ArtifactFiles<'a> {
    records: &'a Path,
    manifest: &'a Path,
    evidence: &'a Path,
}

fn assert_tampered_hash_rejected(fixture: &ExportFixture, files: ArtifactFiles<'_>, temp: &Path) {
    let tampered_dir = temp.join("tampered-copy");
    fs::create_dir(&tampered_dir).unwrap();
    let tampered = tampered_dir.join("episodes.jsonl");
    let mut bytes = fs::read(files.records).unwrap();
    let len = bytes.len();
    bytes[len - 2] = b'X';
    fs::write(&tampered, bytes).unwrap();
    let output = run_generate(&ingest_args(
        fixture,
        &tampered,
        files.manifest,
        Some(files.evidence),
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("artifact SHA-256"));
}

struct EvidenceRejection<'a> {
    fixture: &'a ExportFixture,
    records: &'a Path,
    manifest: &'a Path,
    spec: ProviderEvidenceSpec<'a>,
    expected: &'a str,
}

fn assert_evidence_rejected(case: EvidenceRejection<'_>) {
    let evidence = write_provider_evidence(case.spec);
    let output = run_generate(&ingest_args(
        case.fixture,
        case.records,
        case.manifest,
        Some(&evidence),
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains(case.expected));
}

struct EvidenceBaseline<'a> {
    fixture: &'a ExportFixture,
    records: &'a Path,
    manifest: &'a Path,
    artifact_hash: &'a str,
    temp: &'a Path,
}

fn assert_bad_provider_evidence_rejected(baseline: EvidenceBaseline<'_>) {
    let wrong_revision_text = "0".repeat(40);
    let mut wrong_revision = provider_spec(
        baseline.fixture,
        baseline.temp,
        baseline.artifact_hash,
        "episodes.jsonl",
    );
    wrong_revision.revision = Some(&wrong_revision_text);
    assert_evidence_rejected(EvidenceRejection {
        fixture: baseline.fixture,
        records: baseline.records,
        manifest: baseline.manifest,
        spec: wrong_revision,
        expected: "revision differs",
    });
    let wrong_binding_text = "0".repeat(64);
    let mut wrong_binding = provider_spec(
        baseline.fixture,
        baseline.temp,
        baseline.artifact_hash,
        "episodes.jsonl",
    );
    wrong_binding.artifact_binding = Some(&wrong_binding_text);
    assert_evidence_rejected(EvidenceRejection {
        fixture: baseline.fixture,
        records: baseline.records,
        manifest: baseline.manifest,
        spec: wrong_binding,
        expected: "not bound",
    });
}

fn assert_rejection_audit(fixture: &ExportFixture) {
    let report = report_json(&fixture.config, &fixture.state);
    assert!(report["telemetry"]["rejected"].as_u64().unwrap() >= 6);
    assert!(report["audit"]["ingest_rejected"].as_u64().unwrap() >= 6);
    assert!(
        report["audit"]["rejection_reasons"]
            .as_object()
            .unwrap()
            .keys()
            .any(|reason| reason == "critical_failure")
    );
}

fn assert_no_import_output(fixture: &ExportFixture) {
    assert!(
        !fixture.raw.read_dir().unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("-import-")
        }),
        "rejected imports write no output directory"
    );
}

fn assert_artifact_mutations_rejected(fixture: &ExportFixture, temp: &Path) {
    for (name, mutate, expected) in [
        (
            "fallback.jsonl",
            fallback_model as fn(&mut [Value]),
            "fallback or mixed-model",
        ),
        (
            "unknown.jsonl",
            inject_unknown_field as fn(&mut [Value]),
            "",
        ),
        (
            "harmful.jsonl",
            harmful_response as fn(&mut [Value]),
            "critical-failure",
        ),
        (
            "run-mismatch.jsonl",
            different_run as fn(&mut [Value]),
            "run identity",
        ),
    ] {
        assert_artifact_rejected(
            RejectionCase {
                fixture,
                temp,
                name,
                expected,
            },
            mutate,
        );
    }
}

#[test]
fn artifact_tampering_fallback_unknown_fields_and_bad_evidence_fail_before_write() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, artifact_hash, evidence) =
        write_standard_artifact(temp.path(), &fixture, "episodes.jsonl", &[0]);
    assert_tampered_hash_rejected(
        &fixture,
        ArtifactFiles {
            records: &records,
            manifest: &manifest,
            evidence: &evidence,
        },
        temp.path(),
    );
    assert_artifact_mutations_rejected(&fixture, temp.path());
    assert_bad_provider_evidence_rejected(EvidenceBaseline {
        fixture: &fixture,
        records: &records,
        manifest: &manifest,
        artifact_hash: &artifact_hash,
        temp: temp.path(),
    });
    assert_rejection_audit(&fixture);
    assert_no_import_output(&fixture);
}

#[test]
fn provider_evidence_reused_across_artifacts_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (_first_records, _first_manifest, first_hash, first_evidence) =
        write_standard_artifact(temp.path(), &fixture, "first.jsonl", &[0]);
    let (second_records, second_manifest, second_hash, _second_evidence) =
        write_standard_artifact(temp.path(), &fixture, "second.jsonl", &[1]);
    assert_ne!(first_hash, second_hash);

    let output = run_generate(&ingest_args(
        &fixture,
        &second_records,
        &second_manifest,
        Some(&first_evidence),
    ));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not bound"));
}

#[test]
fn provider_evidence_with_wrong_run_identity_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, _hash, evidence) =
        write_standard_artifact(temp.path(), &fixture, "run-evidence.jsonl", &[0]);
    mutate_provider_evidence(&evidence, |evidence_json| {
        evidence_json["run_id"] = "different-run".into();
    });

    let output = run_generate(&ingest_args(&fixture, &records, &manifest, Some(&evidence)));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("exact hyperagent run"));
}

#[test]
fn missing_manifest_run_cannot_hide_mixed_record_runs() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, hash) = make_artifact(
        artifact_spec(temp.path(), "mixed-runs.jsonl", &fixture.pack, &[0, 1]),
        |rows| rows[1]["run_id"] = "another-run".into(),
    );
    let mut metadata: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    metadata.as_object_mut().unwrap().remove("run_id");
    fs::write(&manifest, serde_json::to_vec(&metadata).unwrap()).unwrap();
    let output = run_generate(&ingest_args(&fixture, &records, &manifest, None));
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("inconsistent run identity"));
    assert!(
        !fixture
            .raw
            .join(format!("batch-000001-import-{}", &hash[..12]))
            .exists()
    );
}

#[test]
fn unanimous_record_run_binds_evidence_provenance_and_report() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = setup_export(temp.path());
    let (records, manifest, hash, evidence) =
        write_standard_artifact(temp.path(), &fixture, "unanimous-run.jsonl", &[0, 1]);
    let mut metadata: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    metadata.as_object_mut().unwrap().remove("run_id");
    let manifest_bytes = serde_json::to_vec(&metadata).unwrap();
    fs::write(&manifest, &manifest_bytes).unwrap();

    assert_success(&run_generate(&ingest_args(
        &fixture,
        &records,
        &manifest,
        Some(&evidence),
    )));

    let import_dir = fixture
        .raw
        .join(format!("batch-000001-import-{}", &hash[..12]));
    let report: Value =
        serde_json::from_slice(&fs::read(import_dir.join("run.json")).unwrap()).unwrap();
    assert_eq!(report["run_id"], "run-synthetic");
    assert_eq!(report["quarantined"], false);
    assert_eq!(
        fs::read(import_dir.join("original-manifest.json")).unwrap(),
        manifest_bytes
    );
    let candidates = fs::read_to_string(import_dir.join("candidates.jsonl")).unwrap();
    assert_eq!(candidates.lines().count(), 2);
    for line in candidates.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        assert_eq!(row["provenance"]["teacher"]["run_id"], "run-synthetic");
    }
}
