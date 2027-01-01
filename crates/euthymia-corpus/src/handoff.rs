//! Immutable CPT document handoff emission, deterministic replay, and tamper
//! detection. The handoff objective is separate from SFT/DPO handoffs and
//! contains document rows only — never SFT or preference rows.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

use crate::normalize::{is_lowercase_sha256, normalize_content, sha256_hex, token_count};
use crate::types::*;
use crate::validate::{ValidatedManifest, validate_for_handoff};

pub use crate::types::{CORPUS_FILE, HANDOFF_FILE};

const CORPUS_FILE_FORMAT: &str = "euthymia_cpt_document_jsonl_v1";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HandoffVerification {
    pub valid: bool,
    pub handoff_sha256: String,
    pub manifest_sha256: String,
    pub replayed_identically: bool,
    pub errors: Vec<String>,
}

fn valid_release(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

pub fn render_handoff(handoff: &CptHandoff) -> Result<Vec<u8>> {
    let mut rendered = serde_json::to_vec_pretty(handoff)?;
    rendered.push(b'\n');
    Ok(rendered)
}

/// Build the deterministic handoff metadata and corpus payload bytes from a
/// validated manifest. Eligible documents are sorted by document_id, and each
/// exported row is a CPT document row with no SFT/DPO fields.
pub fn build_artifacts(
    validated: &ValidatedManifest,
    release_version: &str,
) -> Result<(CptHandoff, Vec<u8>)> {
    ensure!(
        valid_release(release_version),
        "release_version must be nonblank and contain only ASCII letters, digits, '-', '_', '.', ':'"
    );
    let manifest = &validated.loaded.manifest;
    let mut eligible_indices: Vec<usize> = validated
        .analyzed
        .iter()
        .enumerate()
        .filter(|(_, analyzed)| analyzed.eligible)
        .map(|(index, _)| index)
        .collect();
    eligible_indices.sort_by(|&left, &right| {
        manifest.documents[left]
            .document_id
            .cmp(&manifest.documents[right].document_id)
    });

    let mut payload: Vec<u8> = Vec::new();
    let mut handoff_documents = Vec::with_capacity(eligible_indices.len());
    let mut provenance = Vec::with_capacity(eligible_indices.len());
    let mut total_tokens = 0u64;
    let mut total_loss = 0u64;
    let mut token_cursor = 0u64;

    for (line_index, &index) in eligible_indices.iter().enumerate() {
        let doc = &manifest.documents[index];
        let analyzed = &validated.analyzed[index];
        let tokens = analyzed.token_count;
        let loss = analyzed.expected_loss_bearing_tokens;
        ensure!(
            loss == tokens,
            "eligible CPT document {} must have loss-bearing tokens equal to its token count",
            doc.document_id
        );
        let digest = sha256_hex(analyzed.normalized_content.as_bytes());
        ensure!(
            digest == doc.normalized_content_sha256,
            "eligible document {} digest did not re-verify",
            doc.document_id
        );
        let row = CorpusDocumentRow {
            format: CORPUS_ROW_FORMAT.to_string(),
            document_id: doc.document_id.clone(),
            split: doc.split,
            domain: doc.domain,
            source_work_id: doc.source_work_id.clone(),
            section: doc.section.clone(),
            source_family: doc.source_family.clone(),
            text: analyzed.normalized_content.clone(),
            token_count: tokens,
            loss_bearing_tokens: loss,
            normalized_content_sha256: doc.normalized_content_sha256.clone(),
        };
        let line = serde_json::to_string(&row)?;
        payload.extend_from_slice(line.as_bytes());
        payload.push(b'\n');
        let token_start = token_cursor;
        let token_end = token_cursor + tokens;
        token_cursor = token_end;
        total_tokens += tokens;
        total_loss += loss;
        handoff_documents.push(HandoffDocument {
            document_id: doc.document_id.clone(),
            line: line_index as u64 + 1,
            token_start,
            token_end,
            token_count: tokens,
            loss_bearing_tokens: loss,
            domain: doc.domain,
            split: doc.split,
            source_work_id: doc.source_work_id.clone(),
            section: doc.section.clone(),
            source_family: doc.source_family.clone(),
            normalized_content_sha256: doc.normalized_content_sha256.clone(),
        });
        provenance.push(DocumentProvenance {
            document_id: doc.document_id.clone(),
            source_work_id: doc.source_work_id.clone(),
            source_revision: doc.source_revision.clone(),
            section: doc.section.clone(),
            source_family: doc.source_family.clone(),
            parent_document_id: doc.parent_document_id.clone(),
            material_type: doc.material_type,
            origin: doc.origin.clone(),
            lineage: doc.lineage.clone(),
            domain: doc.domain,
            split: doc.split,
            rights: doc.rights.clone(),
            evidence: doc.evidence.clone(),
            verification: doc.verification.clone(),
        });
    }

    let file = HandoffFile {
        path: CORPUS_FILE.to_string(),
        format: CORPUS_FILE_FORMAT.to_string(),
        sha256: sha256_hex(&payload),
        byte_count: payload.len() as u64,
        document_count: handoff_documents.len() as u64,
        token_count: total_tokens,
        loss_bearing_tokens: total_loss,
        split: Split::CptTrain,
    };
    let handoff = CptHandoff {
        schema: HANDOFF_SCHEMA.to_string(),
        schema_version: HANDOFF_SCHEMA_VERSION,
        objective: HANDOFF_OBJECTIVE.to_string(),
        corpus_id: manifest.corpus_id.clone(),
        release_version: release_version.to_string(),
        manifest_sha256: validated.loaded.sha256.clone(),
        tokenizer: manifest.tokenizer.clone(),
        files: vec![file],
        documents: handoff_documents,
        source_weights: validated.report.eligible.by_domain.clone(),
        provenance,
        exclusions: validated.report.exclusions.clone(),
        coverage_gaps: validated.report.coverage_gaps.clone(),
        total_documents: eligible_indices.len() as u64,
        total_token_count: total_tokens,
        total_loss_bearing_tokens: total_loss,
        limitations: vec![
            "Offline infrastructure only: this handoff does not fetch, generate, train on, publish, or redistribute source works.".to_string(),
            "Token counts use the declared deterministic offline tokenizer revision; register a production tokenizer before claiming production CPT token counts.".to_string(),
            "Overlap checks are deterministic digest, source-lineage, and token-shingle checks; they are not embeddings or human review, and near-threshold pairs are routed to review.".to_string(),
            "Rights and review evidence are declared metadata that the validator checks for presence and consistency; it does not authenticate external evidence or reviewers.".to_string(),
            "Objective is a separate CPT document objective. No SFT or preference rows are present in this handoff.".to_string(),
        ],
    };
    Ok((handoff, payload))
}

fn create_new_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("failed to create {}", path.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("failed to write {}", path.display()))?;
    file.sync_all().ok();
    Ok(())
}

/// Emit an immutable CPT handoff into a fresh output directory. Existing
/// paths are refused so an earlier release can never be overwritten.
pub fn emit_handoff(
    manifest_path: &Path,
    release_version: &str,
    out_dir: &Path,
) -> Result<CptHandoff> {
    let validated = validate_for_handoff(manifest_path)?;
    let (handoff, payload) = build_artifacts(&validated, release_version)?;
    let handoff_bytes = render_handoff(&handoff)?;
    if out_dir.exists() {
        bail!(
            "handoff output path already exists; emit each release to a fresh directory: {}",
            out_dir.display()
        );
    }
    if let Some(parent) = out_dir.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create parent {}", parent.display()))?;
    }
    fs::create_dir(out_dir)
        .with_context(|| format!("failed to create handoff directory {}", out_dir.display()))?;
    let corpus_path = out_dir.join(CORPUS_FILE);
    let handoff_path = out_dir.join(HANDOFF_FILE);
    let result = (|| -> Result<()> {
        create_new_file(&corpus_path, &payload)?;
        create_new_file(&handoff_path, &handoff_bytes)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&corpus_path);
        let _ = fs::remove_file(&handoff_path);
        let _ = fs::remove_dir(out_dir);
    }
    result?;
    Ok(handoff)
}

fn handoff_file_path(handoff_path: &Path) -> PathBuf {
    if handoff_path.is_dir() {
        handoff_path.join(HANDOFF_FILE)
    } else {
        handoff_path.to_path_buf()
    }
}

/// Verify an emitted handoff against a manifest: check file digests, document
/// boundaries, row contents, provenance metadata, and deterministic replay.
pub fn verify_handoff(handoff_path: &Path, manifest_path: &Path) -> Result<HandoffVerification> {
    let handoff_file = handoff_file_path(handoff_path);
    let base_dir = handoff_file
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let handoff_bytes = fs::read(&handoff_file)
        .with_context(|| format!("failed to read {}", handoff_file.display()))?;
    let handoff_sha256 = sha256_hex(&handoff_bytes);
    let manifest_bytes = fs::read(manifest_path)
        .with_context(|| format!("failed to read manifest {}", manifest_path.display()))?;
    let manifest_sha256 = sha256_hex(&manifest_bytes);

    let mut verification = HandoffVerification {
        valid: false,
        handoff_sha256,
        manifest_sha256: manifest_sha256.clone(),
        replayed_identically: false,
        errors: Vec::new(),
    };
    let handoff: CptHandoff = match serde_json::from_slice(&handoff_bytes) {
        Ok(handoff) => handoff,
        Err(error) => {
            verification
                .errors
                .push(format!("handoff failed to parse: {error}"));
            return Ok(verification);
        }
    };
    if handoff.schema != HANDOFF_SCHEMA
        || handoff.schema_version != HANDOFF_SCHEMA_VERSION
        || handoff.objective != HANDOFF_OBJECTIVE
    {
        verification.errors.push(format!(
            "handoff must declare schema {HANDOFF_SCHEMA} version {HANDOFF_SCHEMA_VERSION} objective {HANDOFF_OBJECTIVE}"
        ));
    }
    if !valid_release(&handoff.release_version) {
        verification
            .errors
            .push("handoff release_version is not valid".to_string());
    }
    if handoff.manifest_sha256 != manifest_sha256 {
        verification.errors.push(format!(
            "manifest digest mismatch: handoff declares {} but manifest is {}",
            handoff.manifest_sha256, manifest_sha256
        ));
    }
    if handoff.files.len() != 1 {
        verification
            .errors
            .push("handoff must bind exactly one corpus file".to_string());
    }
    for file in &handoff.files {
        if file.path != CORPUS_FILE || file.format != CORPUS_FILE_FORMAT {
            verification.errors.push(format!(
                "handoff file entry must be {CORPUS_FILE} with format {CORPUS_FILE_FORMAT}"
            ));
            continue;
        }
        match fs::read(base_dir.join(&file.path)) {
            Ok(bytes) => {
                let actual = sha256_hex(&bytes);
                if actual != file.sha256 {
                    verification.errors.push(format!(
                        "corpus file digest mismatch: declared {} but actual {}",
                        file.sha256, actual
                    ));
                }
                if bytes.len() as u64 != file.byte_count {
                    verification.errors.push(format!(
                        "corpus byte_count mismatch: declared {} but actual {}",
                        file.byte_count,
                        bytes.len()
                    ));
                }
                let lines: Vec<&str> = if bytes.is_empty() {
                    Vec::new()
                } else {
                    std::str::from_utf8(&bytes).unwrap_or("").lines().collect()
                };
                if lines.len() as u64 != file.document_count {
                    verification.errors.push(format!(
                        "corpus document_count mismatch: declared {} but actual {}",
                        file.document_count,
                        lines.len()
                    ));
                }
                let mut row_tokens = 0u64;
                let mut row_loss = 0u64;
                let mut seen_ids = std::collections::HashSet::new();
                for (line_index, line) in lines.iter().enumerate() {
                    let row: CorpusDocumentRow = match serde_json::from_str(line) {
                        Ok(row) => row,
                        Err(error) => {
                            verification.errors.push(format!(
                                "corpus row {} failed to parse: {error}",
                                line_index + 1
                            ));
                            continue;
                        }
                    };
                    if row.format != CORPUS_ROW_FORMAT {
                        verification.errors.push(format!(
                            "corpus row {} has format {}",
                            line_index + 1,
                            row.format
                        ));
                    }
                    if !seen_ids.insert(row.document_id.clone()) {
                        verification
                            .errors
                            .push(format!("duplicate corpus document_id {}", row.document_id));
                    }
                    let normalized = normalize_content(&row.text);
                    if normalized != row.text {
                        verification.errors.push(format!(
                            "corpus row {} text is not normalized",
                            line_index + 1
                        ));
                    }
                    let digest = sha256_hex(row.text.as_bytes());
                    if digest != row.normalized_content_sha256 {
                        verification
                            .errors
                            .push(format!("corpus row {} digest mismatch", line_index + 1));
                    }
                    let tokens = token_count(&row.text);
                    if tokens != row.token_count {
                        verification.errors.push(format!(
                            "corpus row {} token_count mismatch: declared {} but actual {}",
                            line_index + 1,
                            row.token_count,
                            tokens
                        ));
                    }
                    if row.loss_bearing_tokens != row.token_count {
                        verification.errors.push(format!(
                            "corpus row {} loss_bearing_tokens must equal token_count for cpt_train",
                            line_index + 1
                        ));
                    }
                    row_tokens += row.token_count;
                    row_loss += row.loss_bearing_tokens;
                    if let Some(declared) = handoff.documents.get(line_index)
                        && (declared.document_id != row.document_id
                            || declared.domain != row.domain
                            || declared.split != row.split
                            || declared.source_work_id != row.source_work_id
                            || declared.section != row.section
                            || declared.source_family != row.source_family
                            || declared.token_count != row.token_count
                            || declared.loss_bearing_tokens != row.loss_bearing_tokens
                            || declared.normalized_content_sha256 != row.normalized_content_sha256)
                    {
                        verification.errors.push(format!(
                            "handoff document boundary entry {} does not match corpus row {}",
                            line_index + 1,
                            line_index + 1
                        ));
                    }
                }
                if row_tokens != file.token_count || row_loss != file.loss_bearing_tokens {
                    verification.errors.push(format!(
                        "corpus token totals mismatch: declared {}/{} but rows sum {}/{}",
                        file.token_count, file.loss_bearing_tokens, row_tokens, row_loss
                    ));
                }
            }
            Err(error) => verification.errors.push(format!(
                "failed to read corpus file {}: {error}",
                base_dir.join(&file.path).display()
            )),
        }
    }

    // Deterministic replay against the manifest.
    match validate_for_handoff(manifest_path) {
        Ok(validated) => match build_artifacts(&validated, &handoff.release_version) {
            Ok((expected_handoff, expected_payload)) => {
                let expected_bytes = render_handoff(&expected_handoff)?;
                let actual_payload = fs::read(base_dir.join(CORPUS_FILE)).unwrap_or_default();
                let handoff_identical = expected_bytes == handoff_bytes;
                let payload_identical = expected_payload == actual_payload;
                let metadata_identical = expected_handoff == handoff;
                if !metadata_identical {
                    verification.errors.push(
                        "handoff metadata does not match deterministic replay from the manifest"
                            .to_string(),
                    );
                }
                if !handoff_identical {
                    verification.errors.push(
                        "handoff bytes do not match canonical deterministic replay".to_string(),
                    );
                }
                if !payload_identical {
                    verification.errors.push(
                        "corpus payload does not match deterministic replay from the manifest"
                            .to_string(),
                    );
                }
                verification.replayed_identically =
                    metadata_identical && handoff_identical && payload_identical;
            }
            Err(error) => verification
                .errors
                .push(format!("deterministic replay failed: {error:#}")),
        },
        Err(error) => verification.errors.push(format!(
            "manifest validation failed during replay: {error:#}"
        )),
    }

    verification.valid = verification.errors.is_empty() && verification.replayed_identically;
    Ok(verification)
}

/// Standalone row validation helper used by tests and downstream consumers to
/// assert the payload cannot carry SFT/DPO row fields.
pub fn payload_is_cpt_document_only(row: &CorpusDocumentRow) -> bool {
    row.format == CORPUS_ROW_FORMAT
        && is_lowercase_sha256(&row.normalized_content_sha256)
        && row.loss_bearing_tokens == row.token_count
}
