//! Offline fixtures and negative cases for the CPT corpus manifest,
//! validation report, immutable handoff, tamper detection, and replay.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use euthymia_corpus::normalize::{normalize_content, sha256_hex, token_count};
use euthymia_corpus::{
    CORPUS_FILE, CORPUS_ROW_FORMAT, HANDOFF_FILE, HANDOFF_OBJECTIVE, HANDOFF_SCHEMA,
    MANIFEST_SCHEMA, REPORT_SCHEMA, ValidationReport, emit_handoff, payload_is_cpt_document_only,
    validate_manifest, verify_handoff,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn valid_value() -> Value {
    serde_json::from_str(&fs::read_to_string(fixture_root().join("valid.json")).unwrap()).unwrap()
}

fn unique_dir(label: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "euthymia-corpus-{label}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy_content(dest: &Path) {
    let content_dest = dest.join("content");
    fs::create_dir_all(&content_dest).unwrap();
    for entry in fs::read_dir(fixture_root().join("content")).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_file() {
            fs::copy(&path, content_dest.join(entry.file_name())).unwrap();
        }
    }
}

struct TestManifest {
    dir: PathBuf,
    path: PathBuf,
    report: ValidationReport,
}

impl TestManifest {
    fn new(label: &str, mutate: impl FnOnce(&mut Value)) -> Self {
        let dir = unique_dir(label);
        copy_content(&dir);
        let mut value = valid_value();
        mutate(&mut value);
        let path = dir.join("manifest.json");
        fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        let report = validate_manifest(&path).unwrap().report;
        Self { dir, path, report }
    }
}

impl Drop for TestManifest {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn doc_mut<'a>(value: &'a mut Value, id: &str) -> &'a mut Value {
    value["documents"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|doc| doc["document_id"] == id)
        .unwrap_or_else(|| panic!("missing fixture document {id}"))
}

fn set_content(doc: &mut Value, content_rel: &str) {
    let raw = fs::read_to_string(fixture_root().join(content_rel)).unwrap();
    let normalized = normalize_content(&raw);
    doc["content_path"] = json!(content_rel);
    doc["normalized_content_sha256"] = json!(sha256_hex(normalized.as_bytes()));
    doc["token_count"] = json!(token_count(&normalized));
}

fn assert_code(report: &ValidationReport, code: &str) {
    assert!(
        report.errors.iter().any(|issue| issue.code == code),
        "expected error code {code}, got: {:#?}",
        report.errors
    );
    assert!(!report.valid, "report should be invalid");
}

fn valid_report() -> ValidationReport {
    validate_manifest(&fixture_root().join("valid.json"))
        .unwrap()
        .report
}

#[test]
fn valid_fixture_reports_exact_eligible_tokens_and_exclusions() {
    let report = valid_report();
    assert!(report.valid, "{:#?}", report.errors);
    assert_eq!(report.schema, REPORT_SCHEMA);
    assert_eq!(report.eligible.document_count, 5);
    assert_eq!(report.eligible.loss_bearing_tokens, 105);
    assert_eq!(report.eligible.token_count, 105);
    assert_eq!(
        report
            .eligible
            .by_domain
            .iter()
            .map(|w| w.share_ppm)
            .sum::<u32>(),
        1_000_000
    );
    assert_eq!(report.documents.iter().filter(|d| d.eligible).count(), 5);
    assert_eq!(report.overlap.error_count, 0);
    assert_eq!(report.overlap.review_count, 0);
    // Quarantined, pending, retrieval, development, and excluded docs carry zero tokens.
    for doc in report.documents.iter().filter(|doc| !doc.eligible) {
        assert_eq!(doc.loss_bearing_tokens, 0, "{}", doc.document_id);
    }
    assert!(
        report
            .exclusions
            .iter()
            .any(|e| e.reason.as_str() == "quarantined")
    );
    assert!(
        report
            .exclusions
            .iter()
            .any(|e| e.reason.as_str() == "verification_pending")
    );
    assert!(
        report
            .exclusions
            .iter()
            .any(|e| e.reason.as_str() == "rights_revoked")
    );
    // Declared gap plus computed zero-token domains.
    assert_eq!(report.coverage_gaps.len(), 6, "{:?}", report.coverage_gaps);
    assert!(
        report
            .coverage_gaps
            .iter()
            .any(|g| g.domain == euthymia_corpus::Domain::HumanAiInteractionDependence)
    );
}

#[test]
fn zero_eligible_fixture_reports_zero_tokens_and_never_infers_quota() {
    let report = validate_manifest(&fixture_root().join("zero.json"))
        .unwrap()
        .report;
    assert!(report.valid, "{:#?}", report.errors);
    assert_eq!(report.eligible.document_count, 0);
    assert_eq!(report.eligible.token_count, 0);
    assert_eq!(report.eligible.loss_bearing_tokens, 0);
    assert!(report.eligible.by_domain.is_empty());
    assert_eq!(
        report.coverage_gaps.len(),
        euthymia_corpus::Domain::ALL.len()
    );
}

#[test]
fn validation_report_is_reproducible() {
    let report = valid_report();
    let bytes = euthymia_corpus::validation_report_bytes(&report).unwrap();
    let again = valid_report();
    let bytes_again = euthymia_corpus::validation_report_bytes(&again).unwrap();
    assert_eq!(bytes, bytes_again);
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed["schema"], REPORT_SCHEMA);
    assert_eq!(parsed["eligible"]["loss_bearing_tokens"], 105);
}

#[test]
fn handoff_is_deterministic_immutable_and_tamper_evident() {
    let manifest = fixture_root().join("valid.json");
    let base = unique_dir("handoff");
    let first = base.join("release-1");
    let second = base.join("release-2");
    let handoff = emit_handoff(&manifest, "cpt-fixture-1", &first).unwrap();
    assert_eq!(handoff.schema, HANDOFF_SCHEMA);
    assert_eq!(handoff.objective, HANDOFF_OBJECTIVE);
    assert_eq!(handoff.total_documents, 5);
    assert_eq!(handoff.total_loss_bearing_tokens, 105);
    assert_eq!(
        handoff
            .source_weights
            .iter()
            .map(|w| w.share_ppm)
            .sum::<u32>(),
        1_000_000
    );
    assert_eq!(handoff.documents.len(), 5);
    assert_eq!(handoff.provenance.len(), 5);
    assert_eq!(handoff.files.len(), 1);
    assert_eq!(handoff.files[0].path, CORPUS_FILE);
    assert_eq!(handoff.files[0].loss_bearing_tokens, 105);
    assert_eq!(handoff.documents[0].token_start, 0);
    assert_eq!(
        handoff.documents.last().unwrap().token_end,
        handoff.total_token_count
    );
    // Immutable: emitting again to the same directory is refused.
    let error = emit_handoff(&manifest, "cpt-fixture-1", &first).unwrap_err();
    assert!(error.to_string().contains("already exists"));
    // Deterministic replay to a second fresh directory is byte-identical.
    let second_handoff = emit_handoff(&manifest, "cpt-fixture-1", &second).unwrap();
    assert_eq!(handoff, second_handoff);
    assert_eq!(
        fs::read(first.join(HANDOFF_FILE)).unwrap(),
        fs::read(second.join(HANDOFF_FILE)).unwrap()
    );
    assert_eq!(
        fs::read(first.join(CORPUS_FILE)).unwrap(),
        fs::read(second.join(CORPUS_FILE)).unwrap()
    );
    // Payload contains only CPT document rows with no SFT/DPO keys.
    let payload = fs::read_to_string(first.join(CORPUS_FILE)).unwrap();
    for line in payload.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let keys: BTreeSet<&str> = row
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let expected: BTreeSet<&str> = [
            "format",
            "document_id",
            "split",
            "domain",
            "source_work_id",
            "section",
            "source_family",
            "text",
            "token_count",
            "loss_bearing_tokens",
            "normalized_content_sha256",
        ]
        .into_iter()
        .collect();
        assert_eq!(keys, expected);
        for forbidden in [
            "response",
            "chosen",
            "rejected",
            "messages",
            "user_message",
            "prompt",
        ] {
            assert!(
                !keys.contains(forbidden),
                "forbidden key {forbidden} present"
            );
        }
        let parsed: euthymia_corpus::CorpusDocumentRow = serde_json::from_value(row).unwrap();
        assert_eq!(parsed.format, CORPUS_ROW_FORMAT);
        assert!(payload_is_cpt_document_only(&parsed));
    }
    // Valid verify passes.
    let verification = verify_handoff(&first, &manifest).unwrap();
    assert!(verification.valid, "{:?}", verification.errors);
    assert!(verification.replayed_identically);
    // Tamper with payload content.
    let tampered = base.join("tampered-payload");
    fs::create_dir_all(&tampered).unwrap();
    fs::copy(first.join(HANDOFF_FILE), tampered.join(HANDOFF_FILE)).unwrap();
    let mut payload = fs::read_to_string(first.join(CORPUS_FILE)).unwrap();
    payload = payload.replace("A feeling is information", "A feeling is a command");
    fs::write(tampered.join(CORPUS_FILE), payload).unwrap();
    let verification = verify_handoff(&tampered, &manifest).unwrap();
    assert!(!verification.valid);
    // Tamper with handoff metadata.
    let tampered_meta = base.join("tampered-meta");
    fs::create_dir_all(&tampered_meta).unwrap();
    fs::copy(first.join(CORPUS_FILE), tampered_meta.join(CORPUS_FILE)).unwrap();
    let mut meta: Value =
        serde_json::from_slice(&fs::read(first.join(HANDOFF_FILE)).unwrap()).unwrap();
    meta["total_loss_bearing_tokens"] = json!(999);
    fs::write(
        tampered_meta.join(HANDOFF_FILE),
        serde_json::to_vec_pretty(&meta).unwrap(),
    )
    .unwrap();
    let verification = verify_handoff(&tampered_meta, &manifest).unwrap();
    assert!(!verification.valid);
    // Tamper with manifest bytes: old handoff no longer matches.
    let tampered_manifest = base.join("manifest.json");
    let mut manifest_value = valid_value();
    manifest_value["corpus_id"] = json!("euthymia-cpt-fixture-valid-mutated");
    fs::write(
        &tampered_manifest,
        serde_json::to_vec_pretty(&manifest_value).unwrap(),
    )
    .unwrap();
    let verification = verify_handoff(&first, &tampered_manifest).unwrap();
    assert!(!verification.valid);
    // Verify the valid handoff against the zero manifest also fails.
    let verification = verify_handoff(&first, &fixture_root().join("zero.json")).unwrap();
    assert!(!verification.valid);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn zero_handoff_emits_empty_corpus_and_all_gaps() {
    let base = unique_dir("zero-handoff");
    let out = base.join("release");
    let handoff = emit_handoff(&fixture_root().join("zero.json"), "cpt-zero-1", &out).unwrap();
    assert_eq!(handoff.total_documents, 0);
    assert_eq!(handoff.total_token_count, 0);
    assert_eq!(handoff.total_loss_bearing_tokens, 0);
    assert_eq!(handoff.documents.len(), 0);
    assert!(handoff.source_weights.is_empty());
    assert_eq!(
        handoff.coverage_gaps.len(),
        euthymia_corpus::Domain::ALL.len()
    );
    assert_eq!(fs::read(out.join(CORPUS_FILE)).unwrap().len(), 0);
    let verification = verify_handoff(&out, &fixture_root().join("zero.json")).unwrap();
    assert!(verification.valid, "{:?}", verification.errors);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn exact_overlap_across_splits_is_rejected() {
    let test = TestManifest::new("exact-overlap", |value| {
        let source = doc_mut(value, "doc-emotion-base").clone();
        let dev = doc_mut(value, "doc-boundary-dev");
        dev["content_path"] = source["content_path"].clone();
        dev["normalized_content_sha256"] = source["normalized_content_sha256"].clone();
        dev["token_count"] = source["token_count"].clone();
        dev["loss_bearing_tokens"] = json!(0);
    });
    assert_code(&test.report, "overlap_exact_digest");
}

#[test]
fn semantic_paraphrase_overlap_across_all_held_out_splits_is_rejected() {
    for (split, allowed_use) in [
        ("development", "development_only"),
        ("retrieval", "retrieval_only"),
        ("sealed_evaluation", "evaluation_only"),
    ] {
        let test = TestManifest::new("semantic-overlap", |value| {
            let held_out = doc_mut(value, "doc-boundary-dev");
            set_content(held_out, "content/dev-paraphrase.txt");
            held_out["split"] = json!(split);
            held_out["rights"]["allowed_use"] = json!(allowed_use);
            held_out["loss_bearing_tokens"] = json!(0);
        });
        assert_code(&test.report, "overlap_semantic_similarity");
        let finding = test
            .report
            .overlap
            .findings
            .iter()
            .find(|f| f.kind == euthymia_corpus::OverlapKind::SemanticSimilarity)
            .unwrap();
        assert!(finding.cross_split);
        assert_eq!(finding.jaccard_bps, Some(10_000));
    }
}

#[test]
fn shared_source_family_across_splits_is_rejected() {
    let test = TestManifest::new("source-overlap", |value| {
        let dev = doc_mut(value, "doc-boundary-dev");
        dev["source_work_id"] = json!("work-emotion");
        dev["source_family"] = json!("family-emotion");
        dev["rights"]["allowed_use"] = json!("cpt_training");
        dev["rights"]["redistribution"] = json!("allowed");
    });
    assert_code(&test.report, "overlap_source_family");
    assert_code(&test.report, "conflicting_split");
}

#[test]
fn shared_source_lineage_across_splits_is_rejected() {
    let test = TestManifest::new("lineage-overlap", |value| {
        let synthetic = doc_mut(value, "doc-synthetic-rumination");
        synthetic["split"] = json!("development");
        synthetic["rights"]["allowed_use"] = json!("development_only");
        synthetic["loss_bearing_tokens"] = json!(0);
    });
    assert_code(&test.report, "overlap_source_lineage");
}

#[test]
fn conflicting_permissions_within_source_family_are_rejected() {
    let test = TestManifest::new("conflicting-permissions", |value| {
        let chunk = doc_mut(value, "doc-chunk-emotion-1");
        chunk["rights"]["allowed_use"] = json!("retrieval_only");
        chunk["loss_bearing_tokens"] = json!(0);
    });
    assert_code(&test.report, "conflicting_permissions");
    assert_code(&test.report, "chunk_conflicts_with_parent");
}

#[test]
fn conflicting_split_within_source_family_is_rejected() {
    let test = TestManifest::new("conflicting-split", |value| {
        let chunk = doc_mut(value, "doc-chunk-emotion-1");
        chunk["split"] = json!("development");
        chunk["loss_bearing_tokens"] = json!(0);
    });
    assert_code(&test.report, "conflicting_split");
    assert_code(&test.report, "chunk_conflicts_with_parent");
}

#[test]
fn unknown_rights_must_be_quarantined() {
    let test = TestManifest::new("unknown-rights-verified", |value| {
        let doc = doc_mut(value, "doc-quarantined-rights");
        doc["verification"]["status"] = json!("verified");
        doc["verification"]
            .as_object_mut()
            .unwrap()
            .remove("quarantine_reasons");
        doc["evidence"]["source_fact_check"] = json!({
            "status": "verified",
            "reviewer": "fact-reviewer-q",
            "evidence_sha256": "a".repeat(64)
        });
        doc["evidence"]["independent_review"] = json!({
            "status": "verified",
            "reviewer": "independent-reviewer-q",
            "evidence_sha256": "b".repeat(64)
        });
    });
    assert_code(&test.report, "unknown_rights_not_quarantined");
    assert_code(&test.report, "allowed_use_split_conflict");
}

#[test]
fn self_graded_draft_must_be_quarantined() {
    let test = TestManifest::new("self-graded-verified", |value| {
        let doc = doc_mut(value, "doc-quarantined-self-graded");
        doc["verification"]["status"] = json!("verified");
        doc["verification"]
            .as_object_mut()
            .unwrap()
            .remove("quarantine_reasons");
    });
    assert_code(&test.report, "self_graded_draft_not_quarantined");
}

#[test]
fn sensitive_material_requires_qualified_professional_review() {
    let test = TestManifest::new("sensitive-no-professional", |value| {
        let doc = doc_mut(value, "doc-risk");
        doc["evidence"]["professional_review"] = json!({
            "required": false,
            "status": "pending"
        });
        doc["loss_bearing_tokens"] = json!(0);
    });
    assert_code(
        &test.report,
        "sensitive_material_requires_professional_review",
    );
    // The scenario is the only error: the fixture sets loss to zero.
    assert_eq!(test.report.errors.len(), 1, "{:#?}", test.report.errors);

    let test = TestManifest::new("sensitive-professional-pending", |value| {
        let doc = doc_mut(value, "doc-risk");
        doc["evidence"]["professional_review"]["status"] = json!("pending");
        doc["evidence"]["professional_review"]
            .as_object_mut()
            .unwrap()
            .remove("evidence_sha256");
        doc["loss_bearing_tokens"] = json!(0);
    });
    assert_code(&test.report, "professional_review_not_satisfied");
}

#[test]
fn forbidden_material_types_are_all_rejected() {
    for material in [
        "chat_transcript",
        "personal_record",
        "training_answer",
        "rejected_preference_text",
        "diagnostic_fixture",
        "benchmark_derivative",
    ] {
        let test = TestManifest::new("forbidden-material", |value| {
            doc_mut(value, "doc-boundary-dev")["material_type"] = json!(material);
        });
        assert_code(&test.report, "forbidden_material_type");
    }
}

#[test]
fn embedded_sft_or_preference_row_content_is_rejected() {
    let test = TestManifest::new("embedded-row", |value| {
        let dev = doc_mut(value, "doc-boundary-dev");
        set_content(dev, "content/training-row.txt");
        dev["loss_bearing_tokens"] = json!(0);
    });
    assert_code(&test.report, "embedded_training_row");
}

#[test]
fn digest_and_token_mismatches_are_rejected() {
    let test = TestManifest::new("digest-mismatch", |value| {
        let doc = doc_mut(value, "doc-emotion-base");
        doc["normalized_content_sha256"] = json!("0".repeat(64));
    });
    assert_code(&test.report, "normalized_digest_mismatch");

    let test = TestManifest::new("token-mismatch", |value| {
        let doc = doc_mut(value, "doc-emotion-base");
        let declared = doc["token_count"].as_u64().unwrap();
        doc["token_count"] = json!(declared + 1);
    });
    assert_code(&test.report, "token_count_mismatch");
}

#[test]
fn synthetic_origin_requires_generator_route_and_lineage() {
    let test = TestManifest::new("synthetic-no-generator", |value| {
        doc_mut(value, "doc-synthetic-rumination")["origin"]
            .as_object_mut()
            .unwrap()
            .remove("generator");
    });
    assert_code(&test.report, "synthetic_origin_incomplete");

    let test = TestManifest::new("synthetic-no-route", |value| {
        doc_mut(value, "doc-synthetic-rumination")["origin"]
            .as_object_mut()
            .unwrap()
            .remove("route");
    });
    assert_code(&test.report, "synthetic_origin_incomplete");

    let test = TestManifest::new("synthetic-no-lineage", |value| {
        doc_mut(value, "doc-synthetic-rumination")["lineage"] = json!([]);
    });
    assert_code(&test.report, "lineage_missing");
}

#[test]
fn chunk_lineage_and_boundaries_are_enforced() {
    let test = TestManifest::new("chunk-lineage-missing", |value| {
        doc_mut(value, "doc-chunk-emotion-1")["lineage"] = json!([]);
    });
    assert_code(&test.report, "lineage_not_preserved");

    let test = TestManifest::new("chunk-parent-missing", |value| {
        doc_mut(value, "doc-chunk-emotion-1")["parent_document_id"] = json!("missing-parent");
    });
    assert_code(&test.report, "chunk_parent_missing");

    let test = TestManifest::new("chunk-cross-family", |value| {
        let chunk = doc_mut(value, "doc-chunk-emotion-1");
        chunk["source_family"] = json!("family-cognition");
        chunk["source_work_id"] = json!("work-cognition");
    });
    assert_code(&test.report, "chunk_conflicts_with_parent");
}

#[test]
fn lineage_references_cycles_and_independence_are_enforced() {
    let test = TestManifest::new("unknown-lineage", |value| {
        doc_mut(value, "doc-synthetic-rumination")["lineage"] = json!(["missing-source"]);
    });
    assert_code(&test.report, "unknown_lineage_reference");

    let test = TestManifest::new("lineage-cycle", |value| {
        doc_mut(value, "doc-cognition")["lineage"] = json!(["doc-synthetic-rumination"]);
        doc_mut(value, "doc-synthetic-rumination")["lineage"] = json!(["doc-cognition"]);
    });
    assert_code(&test.report, "lineage_cycle");

    let test = TestManifest::new("reviewer-not-independent", |value| {
        let doc = doc_mut(value, "doc-emotion-base");
        doc["evidence"]["independent_review"]["reviewer"] = json!("fact-reviewer");
    });
    assert_code(&test.report, "reviewer_not_independent");

    let test = TestManifest::new("finding-no-evidence", |value| {
        doc_mut(value, "doc-emotion-base")["verification"]["findings"][0]
            .as_object_mut()
            .unwrap()
            .remove("evidence_sha256");
    });
    assert_code(&test.report, "finding_missing_evidence");
}

#[test]
fn unsupported_tokenizer_revision_is_rejected() {
    let test = TestManifest::new("bad-tokenizer", |value| {
        value["tokenizer"]["revision"] = json!("v2");
    });
    assert_code(&test.report, "unsupported_tokenizer");
}

#[test]
fn handoff_refuses_invalid_manifest() {
    let test = TestManifest::new("invalid-handoff", |value| {
        let doc = doc_mut(value, "doc-emotion-base");
        doc["normalized_content_sha256"] = json!("0".repeat(64));
    });
    let out = test.dir.join("release");
    let error = emit_handoff(&test.path, "cpt-bad-1", &out).unwrap_err();
    assert!(error.to_string().contains("validation failed"));
    assert!(!out.exists());
}

#[test]
fn checked_in_reports_match_revalidation() {
    for (fixture, golden) in [
        ("valid.json", "valid.report.json"),
        ("zero.json", "zero.report.json"),
    ] {
        let report = validate_manifest(&fixture_root().join(fixture))
            .unwrap()
            .report;
        let bytes = euthymia_corpus::validation_report_bytes(&report).unwrap();
        let checked_in = fs::read(fixture_root().join(golden)).unwrap();
        assert_eq!(
            bytes, checked_in,
            "validation report drift for {fixture}; regenerate {golden}"
        );
    }
}

#[test]
fn cli_validate_and_handoff_verify_work_offline() {
    let exe = env!("CARGO_BIN_EXE_euthymia-corpus");
    let dir = unique_dir("cli");
    let report_one = dir.join("report-one.json");
    let report_two = dir.join("report-two.json");
    let output = std::process::Command::new(exe)
        .args([
            "validate",
            "--manifest",
            fixture_root().join("valid.json").to_str().unwrap(),
            "--report",
            report_one.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let output = std::process::Command::new(exe)
        .args([
            "validate",
            "--manifest",
            fixture_root().join("valid.json").to_str().unwrap(),
            "--report",
            report_two.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    assert_eq!(
        fs::read(&report_one).unwrap(),
        fs::read(&report_two).unwrap()
    );
    let output = std::process::Command::new(exe)
        .args([
            "validate",
            "--manifest",
            fixture_root().join("zero.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let zero_report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(zero_report["eligible"]["loss_bearing_tokens"], 0);
    let out = dir.join("release");
    let output = std::process::Command::new(exe)
        .args([
            "handoff",
            "--manifest",
            fixture_root().join("valid.json").to_str().unwrap(),
            "--release",
            "cpt-cli-1",
            "--out",
            out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let output = std::process::Command::new(exe)
        .args([
            "verify-handoff",
            "--handoff",
            out.to_str().unwrap(),
            "--manifest",
            fixture_root().join("valid.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let verification: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(verification["valid"], true);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn checked_in_schemas_match_generated_types() {
    let dir = euthymia_corpus::schema::schemas_dir();
    for (file, schema) in [
        (
            euthymia_corpus::schema::CORPUS_MANIFEST_SCHEMA_FILE,
            euthymia_corpus::schema::corpus_manifest_schema(),
        ),
        (
            euthymia_corpus::schema::CPT_HANDOFF_SCHEMA_FILE,
            euthymia_corpus::schema::cpt_handoff_schema(),
        ),
        (
            euthymia_corpus::schema::CORPUS_REPORT_SCHEMA_FILE,
            euthymia_corpus::schema::validation_report_schema(),
        ),
    ] {
        let expected = euthymia_corpus::schema::render_schema(&schema);
        let actual = fs::read_to_string(dir.join(file)).unwrap();
        assert_eq!(actual, expected, "schema drift in {file}");
    }
    let manifest_schema: Value =
        serde_json::from_str(&fs::read_to_string(dir.join("corpus_manifest.v1.json")).unwrap())
            .unwrap();
    assert!(
        manifest_schema["$id"]
            .as_str()
            .unwrap()
            .ends_with("corpus_manifest.v1.json")
    );
    assert_eq!(MANIFEST_SCHEMA, "euthymia-corpus-manifest-v1");
}
