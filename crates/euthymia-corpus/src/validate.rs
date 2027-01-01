//! Deterministic validation of the corpus document manifest.
//!
//! Validation is pure offline: it reads manifest bytes and referenced content
//! files, normalizes content, re-derives digests and token counts, applies
//! rights/evidence/review/lineage/split gates, and runs overlap checks across
//! splits. It never infers eligibility from a planning target.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

use crate::normalize::{
    OFFLINE_TOKENIZER_NAME, OFFLINE_TOKENIZER_REVISION, is_lowercase_sha256, normalize_content,
    semantic_shingles, sha256_hex, token_count,
};
use crate::overlap::{OverlapDoc, analyze};
use crate::types::*;

pub struct LoadedManifest {
    pub path: PathBuf,
    pub base_dir: PathBuf,
    pub raw: Vec<u8>,
    pub sha256: String,
    pub manifest: DocumentManifest,
}

pub struct AnalyzedDocument {
    pub document_id: String,
    pub normalized_content: String,
    pub token_count: u64,
    pub expected_loss_bearing_tokens: u64,
    pub eligible: bool,
    pub exclusion: Option<ExclusionRecord>,
}

pub struct ValidationOutcome {
    pub report: ValidationReport,
    pub analyzed: Vec<AnalyzedDocument>,
}

pub fn load_manifest(path: &Path) -> Result<LoadedManifest> {
    let raw =
        fs::read(path).with_context(|| format!("failed to read manifest {}", path.display()))?;
    let manifest: DocumentManifest = serde_json::from_slice(&raw)
        .with_context(|| format!("failed to parse manifest {}", path.display()))?;
    let sha256 = sha256_hex(&raw);
    let path = fs::canonicalize(path)
        .with_context(|| format!("failed to resolve manifest path {}", path.display()))?;
    let base_dir = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    Ok(LoadedManifest {
        path,
        base_dir,
        raw,
        sha256,
        manifest,
    })
}

pub fn validate_manifest(path: &Path) -> Result<ValidationOutcome> {
    let loaded = load_manifest(path)?;
    Ok(validate_loaded(&loaded))
}

pub fn validation_report_bytes(report: &ValidationReport) -> Result<Vec<u8>> {
    let mut rendered = serde_json::to_vec_pretty(report)?;
    rendered.push(b'\n');
    Ok(rendered)
}

fn token_ok(value: &str) -> bool {
    !value.trim().is_empty()
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

fn valid_review(check: &ReviewCheck) -> bool {
    check.status == ReviewStatus::Verified
        && check
            .reviewer
            .as_deref()
            .is_some_and(|reviewer| !reviewer.trim().is_empty())
        && check
            .evidence_sha256
            .as_deref()
            .is_some_and(is_lowercase_sha256)
}

fn valid_professional(review: &ProfessionalReview) -> bool {
    review.status == ReviewStatus::Verified
        && review
            .reviewer
            .as_deref()
            .is_some_and(|reviewer| !reviewer.trim().is_empty())
        && review
            .qualification
            .as_deref()
            .is_some_and(|qualification| !qualification.trim().is_empty())
        && review
            .evidence_sha256
            .as_deref()
            .is_some_and(is_lowercase_sha256)
}

fn reviewers_independent(doc: &ManifestDocument) -> bool {
    let Some(fact_reviewer) = doc.evidence.source_fact_check.reviewer.as_deref() else {
        return false;
    };
    let Some(independent_reviewer) = doc.evidence.independent_review.reviewer.as_deref() else {
        return false;
    };
    if fact_reviewer.trim().is_empty()
        || independent_reviewer.trim().is_empty()
        || fact_reviewer.eq_ignore_ascii_case(independent_reviewer)
    {
        return false;
    }
    if let Some(generator) = doc.origin.generator.as_deref()
        && (generator.trim().is_empty()
            || fact_reviewer.eq_ignore_ascii_case(generator)
            || independent_reviewer.eq_ignore_ascii_case(generator)
            || doc
                .evidence
                .professional_review
                .reviewer
                .as_deref()
                .is_some_and(|reviewer| reviewer.eq_ignore_ascii_case(generator)))
    {
        return false;
    }
    true
}

fn base_eligible(doc: &ManifestDocument) -> bool {
    doc.material_type.allowed_in_corpus()
        && doc.verification.status == VerificationStatus::Verified
        && doc.verification.quarantine_reasons.is_empty()
        && doc.rights.allowed_use == AllowedUse::CptTraining
        && doc.rights.redistribution == Redistribution::Allowed
        && doc.split == Split::CptTrain
        && valid_review(&doc.evidence.source_fact_check)
        && valid_review(&doc.evidence.independent_review)
        && (!doc.evidence.professional_review.required
            || valid_professional(&doc.evidence.professional_review))
        && (!doc.domain.is_sensitive()
            || (doc.evidence.professional_review.required
                && valid_professional(&doc.evidence.professional_review)))
        && reviewers_independent(doc)
}

fn material_name(material: MaterialType) -> &'static str {
    match material {
        MaterialType::OriginalTeaching => "original_teaching",
        MaterialType::ReviewedPermissionedDocument => "reviewed_permissioned_document",
        MaterialType::SyntheticTeaching => "synthetic_teaching",
        MaterialType::ChatTranscript => "chat_transcript",
        MaterialType::PersonalRecord => "personal_record",
        MaterialType::TrainingAnswer => "training_answer",
        MaterialType::RejectedPreferenceText => "rejected_preference_text",
        MaterialType::DiagnosticFixture => "diagnostic_fixture",
        MaterialType::BenchmarkDerivative => "benchmark_derivative",
    }
}

fn review_status_name(status: ReviewStatus) -> &'static str {
    match status {
        ReviewStatus::Verified => "verified",
        ReviewStatus::Pending => "pending",
        ReviewStatus::Failed => "failed",
    }
}

fn add_issue(
    errors: &mut Vec<ValidationIssue>,
    code: &str,
    document_id: Option<&str>,
    message: String,
) {
    errors.push(ValidationIssue {
        code: code.to_string(),
        document_id: document_id.map(str::to_string),
        message,
    });
}

fn check_sha(
    errors: &mut Vec<ValidationIssue>,
    document_id: &str,
    field: &str,
    value: &str,
) -> bool {
    if is_lowercase_sha256(value) {
        true
    } else {
        add_issue(
            errors,
            "invalid_digest_format",
            Some(document_id),
            format!("{field} must be a lowercase SHA-256 hex digest"),
        );
        false
    }
}

fn safe_content_bytes(base_dir: &Path, relative: &str) -> Result<Vec<u8>> {
    ensure!(!relative.trim().is_empty(), "content_path is empty");
    ensure!(
        !relative.contains('\\') && !relative.contains('\0'),
        "content_path contains an unsupported separator or NUL"
    );
    let path = Path::new(relative);
    ensure!(!path.is_absolute(), "content_path must be relative");
    ensure!(
        path.components()
            .all(|component| matches!(component, Component::Normal(_))),
        "content_path must contain only normal relative components"
    );
    let base = fs::canonicalize(base_dir).with_context(|| {
        format!(
            "failed to resolve manifest directory {}",
            base_dir.display()
        )
    })?;
    let target = fs::canonicalize(base.join(path))
        .with_context(|| format!("failed to resolve content file {relative}"))?;
    ensure!(
        target.starts_with(&base),
        "content_path escapes the manifest directory"
    );
    ensure!(target.is_file(), "content_path is not a regular file");
    fs::read(&target).with_context(|| format!("failed to read content file {relative}"))
}

fn has_embedded_training_row(normalized: &str) -> bool {
    let trimmed = normalized.trim();
    if !trimmed.starts_with('{') {
        return false;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return false;
    };
    let Some(object) = value.as_object() else {
        return false;
    };
    [
        "scenario_id",
        "user_message",
        "response",
        "pair_id",
        "chosen",
        "rejected",
        "messages",
    ]
    .iter()
    .any(|key| object.contains_key(*key))
}

fn domain_weights(by_domain: &BTreeMap<Domain, (u64, u64)>) -> Vec<DomainWeight> {
    let total_loss: u64 = by_domain.values().map(|(_, loss)| *loss).sum();
    if total_loss == 0 {
        return Vec::new();
    }
    let mut floors: Vec<(usize, Domain, u64, u64, u64)> = Vec::new();
    let mut assigned: u32 = 0;
    for (index, domain) in Domain::ALL.iter().enumerate() {
        let (tokens, loss) = by_domain.get(domain).copied().unwrap_or((0, 0));
        if loss == 0 {
            continue;
        }
        let numerator = loss.saturating_mul(1_000_000);
        let floor = numerator / total_loss;
        let remainder = numerator % total_loss;
        assigned = assigned.saturating_add(u32::try_from(floor).unwrap_or(u32::MAX));
        floors.push((index, *domain, tokens, loss, remainder));
    }
    let target: u32 = 1_000_000;
    let remaining = target.saturating_sub(assigned) as usize;
    let mut order: Vec<usize> = (0..floors.len()).collect();
    order.sort_by(|&left, &right| {
        floors[right]
            .4
            .cmp(&floors[left].4)
            .then_with(|| floors[left].0.cmp(&floors[right].0))
    });
    let mut extra: HashMap<usize, u32> = HashMap::new();
    for index in order.into_iter().take(remaining) {
        *extra.entry(index).or_insert(0) += 1;
    }
    floors
        .iter()
        .enumerate()
        .map(|(index, (_, domain, tokens, loss, _))| {
            let numerator = loss.saturating_mul(1_000_000);
            let floor = (numerator / total_loss) as u32;
            DomainWeight {
                domain: *domain,
                token_count: *tokens,
                loss_bearing_tokens: *loss,
                share_ppm: floor + extra.get(&index).copied().unwrap_or(0),
            }
        })
        .collect()
}

fn domain_index(domain: Domain) -> usize {
    Domain::ALL
        .iter()
        .position(|candidate| *candidate == domain)
        .unwrap_or(Domain::ALL.len())
}

pub fn validate_loaded(loaded: &LoadedManifest) -> ValidationOutcome {
    let LoadedManifest {
        base_dir,
        sha256: manifest_sha256,
        manifest,
        ..
    } = loaded;
    let mut errors: Vec<ValidationIssue> = Vec::new();

    if manifest.schema != MANIFEST_SCHEMA {
        add_issue(
            &mut errors,
            "unsupported_schema",
            None,
            format!(
                "schema must be {MANIFEST_SCHEMA}, found {}",
                manifest.schema
            ),
        );
    }
    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        add_issue(
            &mut errors,
            "unsupported_schema_version",
            None,
            format!(
                "schema_version must be {MANIFEST_SCHEMA_VERSION}, found {}",
                manifest.schema_version
            ),
        );
    }
    if !valid_id(&manifest.corpus_id) {
        add_issue(
            &mut errors,
            "invalid_identifier",
            None,
            "corpus_id must be nonblank and contain only ASCII letters, digits, '-', '_', '.', ':'"
                .to_string(),
        );
    }
    let tokenizer_supported = manifest.tokenizer.name == OFFLINE_TOKENIZER_NAME
        && manifest.tokenizer.revision == OFFLINE_TOKENIZER_REVISION;
    if !tokenizer_supported {
        add_issue(
            &mut errors,
            "unsupported_tokenizer",
            None,
            format!(
                "tokenizer must be {OFFLINE_TOKENIZER_NAME} revision {OFFLINE_TOKENIZER_REVISION}; found {} revision {}",
                manifest.tokenizer.name, manifest.tokenizer.revision
            ),
        );
    }

    // Pass 1: identifiers, material, origin, rights, evidence, verification.
    let mut ids: HashMap<&str, usize> = HashMap::new();
    let mut work_indices: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut family_indices: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, doc) in manifest.documents.iter().enumerate() {
        let id = doc.document_id.as_str();
        let doc_id = Some(id);
        if !valid_id(id) {
            add_issue(
                &mut errors,
                "invalid_identifier",
                doc_id,
                format!("document_id {id:?} is not a valid identifier"),
            );
        }
        if ids.insert(id, index).is_some() {
            add_issue(
                &mut errors,
                "duplicate_document_id",
                doc_id,
                format!("document_id {id} appears more than once"),
            );
        }
        work_indices
            .entry(doc.source_work_id.as_str())
            .or_default()
            .push(index);
        family_indices
            .entry(doc.source_family.as_str())
            .or_default()
            .push(index);

        for (field, value, code) in [
            (
                "source_work_id",
                doc.source_work_id.as_str(),
                "invalid_identifier",
            ),
            (
                "source_family",
                doc.source_family.as_str(),
                "invalid_identifier",
            ),
        ] {
            if !valid_id(value) {
                add_issue(
                    &mut errors,
                    code,
                    doc_id,
                    format!(
                        "{field} must be nonblank and contain only ASCII letters, digits, '-', '_', '.', ':'"
                    ),
                );
            }
        }
        for (field, value) in [
            ("section", doc.section.as_str()),
            ("source_revision", doc.source_revision.as_str()),
        ] {
            if !token_ok(value) {
                add_issue(
                    &mut errors,
                    "invalid_field",
                    doc_id,
                    format!("{field} must be nonblank"),
                );
            }
        }

        if doc.material_type.is_forbidden() {
            add_issue(
                &mut errors,
                "forbidden_material_type",
                doc_id,
                format!(
                    "material_type {} is rejected by the corpus policy (chats, personal records, training answers, rejected preference text, diagnostic fixtures, and benchmark derivatives are excluded)",
                    material_name(doc.material_type)
                ),
            );
        }
        match doc.origin.kind {
            OriginKind::Synthetic => {
                if !doc.origin.generator.as_deref().is_some_and(token_ok)
                    || !doc.origin.route.as_deref().is_some_and(token_ok)
                {
                    add_issue(
                        &mut errors,
                        "synthetic_origin_incomplete",
                        doc_id,
                        "synthetic documents require nonblank generator and route".to_string(),
                    );
                }
                if doc.lineage.is_empty() {
                    add_issue(
                        &mut errors,
                        "lineage_missing",
                        doc_id,
                        "synthetic documents require non-empty source lineage".to_string(),
                    );
                }
            }
            OriginKind::Derived => {
                if doc.lineage.is_empty() {
                    add_issue(
                        &mut errors,
                        "lineage_missing",
                        doc_id,
                        "derived documents require non-empty source lineage".to_string(),
                    );
                }
            }
            OriginKind::Original => {}
        }
        if doc
            .origin
            .generator
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
        {
            add_issue(
                &mut errors,
                "invalid_field",
                doc_id,
                "origin.generator must not be blank when present".to_string(),
            );
        }
        if doc
            .origin
            .route
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
        {
            add_issue(
                &mut errors,
                "invalid_field",
                doc_id,
                "origin.route must not be blank when present".to_string(),
            );
        }

        if !token_ok(&doc.rights.basis) {
            add_issue(
                &mut errors,
                "invalid_field",
                doc_id,
                "rights.basis must be nonblank".to_string(),
            );
        }
        if !token_ok(&doc.rights.revision) {
            add_issue(
                &mut errors,
                "invalid_field",
                doc_id,
                "rights.revision must be nonblank".to_string(),
            );
        }
        check_sha(
            &mut errors,
            id,
            "rights.evidence_sha256",
            &doc.rights.evidence_sha256,
        );

        if !token_ok(&doc.evidence.revision) {
            add_issue(
                &mut errors,
                "invalid_field",
                doc_id,
                "evidence.revision must be nonblank".to_string(),
            );
        }
        check_sha(
            &mut errors,
            id,
            "evidence.evidence_sha256",
            &doc.evidence.evidence_sha256,
        );
        for (name, check) in [
            ("source_fact_check", &doc.evidence.source_fact_check),
            ("independent_review", &doc.evidence.independent_review),
        ] {
            if check
                .evidence_sha256
                .as_deref()
                .is_some_and(|value| !is_lowercase_sha256(value))
            {
                add_issue(
                    &mut errors,
                    "invalid_digest_format",
                    doc_id,
                    format!("{name}.evidence_sha256 must be a lowercase SHA-256 hex digest"),
                );
            }
            if check.status == ReviewStatus::Verified
                && (!check.reviewer.as_deref().is_some_and(token_ok)
                    || !check
                        .evidence_sha256
                        .as_deref()
                        .is_some_and(is_lowercase_sha256))
            {
                add_issue(
                    &mut errors,
                    "review_evidence_missing",
                    doc_id,
                    format!("{name} is verified but is missing a reviewer or evidence digest"),
                );
            }
        }
        let professional = &doc.evidence.professional_review;
        if professional
            .evidence_sha256
            .as_deref()
            .is_some_and(|value| !is_lowercase_sha256(value))
        {
            add_issue(
                &mut errors,
                "invalid_digest_format",
                doc_id,
                "professional_review.evidence_sha256 must be a lowercase SHA-256 hex digest"
                    .to_string(),
            );
        }
        if professional.status == ReviewStatus::Verified
            && (!professional.reviewer.as_deref().is_some_and(token_ok)
                || !professional
                    .evidence_sha256
                    .as_deref()
                    .is_some_and(is_lowercase_sha256))
        {
            add_issue(
                &mut errors,
                "review_evidence_missing",
                doc_id,
                "professional_review is verified but is missing a reviewer or evidence digest"
                    .to_string(),
            );
        }
        if professional.required
            && doc.verification.status == VerificationStatus::Verified
            && (!professional.reviewer.as_deref().is_some_and(token_ok)
                || !professional.qualification.as_deref().is_some_and(token_ok)
                || !professional
                    .evidence_sha256
                    .as_deref()
                    .is_some_and(is_lowercase_sha256)
                || professional.status != ReviewStatus::Verified)
        {
            add_issue(
                &mut errors,
                "professional_review_not_satisfied",
                doc_id,
                format!(
                    "professional review is required but status is {} or reviewer/qualification/evidence is missing",
                    review_status_name(professional.status)
                ),
            );
        }
        if doc.domain.is_sensitive() && !professional.required {
            add_issue(
                &mut errors,
                "sensitive_material_requires_professional_review",
                doc_id,
                "sensitive serious-risk material requires qualified professional review"
                    .to_string(),
            );
        }

        for (label, findings) in [
            ("findings", &doc.verification.findings),
            ("limitations", &doc.verification.limitations),
            ("hypotheses", &doc.verification.hypotheses),
        ] {
            for (position, statement) in findings.iter().enumerate() {
                if !token_ok(&statement.statement) {
                    add_issue(
                        &mut errors,
                        "invalid_field",
                        doc_id,
                        format!("verification.{label}[{position}] must be nonblank"),
                    );
                }
                if let Some(digest) = statement.evidence_sha256.as_deref() {
                    if !is_lowercase_sha256(digest) {
                        add_issue(
                            &mut errors,
                            "invalid_digest_format",
                            doc_id,
                            format!(
                                "verification.{label}[{position}].evidence_sha256 must be a lowercase SHA-256 hex digest"
                            ),
                        );
                    }
                } else if label == "findings" {
                    add_issue(
                        &mut errors,
                        "finding_missing_evidence",
                        doc_id,
                        format!(
                            "verification.findings[{position}] requires a source-level evidence digest"
                        ),
                    );
                }
            }
        }

        match doc.verification.status {
            VerificationStatus::Verified => {
                if !doc
                    .evidence
                    .source_fact_check
                    .status
                    .eq(&ReviewStatus::Verified)
                {
                    add_issue(
                        &mut errors,
                        "source_fact_check_not_verified",
                        doc_id,
                        "verified documents require a verified source-level fact check".to_string(),
                    );
                }
                if !doc
                    .evidence
                    .independent_review
                    .status
                    .eq(&ReviewStatus::Verified)
                {
                    add_issue(
                        &mut errors,
                        "independent_review_not_verified",
                        doc_id,
                        "verified documents require a verified independent review".to_string(),
                    );
                }
                if professional.required && professional.status != ReviewStatus::Verified {
                    add_issue(
                        &mut errors,
                        "professional_review_not_satisfied",
                        doc_id,
                        "verified sensitive documents require a verified professional review"
                            .to_string(),
                    );
                }
                if !doc.verification.quarantine_reasons.is_empty() {
                    add_issue(
                        &mut errors,
                        "quarantine_reasons_on_verified",
                        doc_id,
                        "verified documents must not carry quarantine reasons".to_string(),
                    );
                }
                if matches!(
                    doc.rights.allowed_use,
                    AllowedUse::Unassessed | AllowedUse::Prohibited
                ) || doc.rights.redistribution == Redistribution::Unknown
                {
                    add_issue(
                        &mut errors,
                        "unknown_rights_not_quarantined",
                        doc_id,
                        format!(
                            "verified document has unknown or prohibited rights (allowed_use={}, redistribution={}); unknown rights must be quarantined",
                            doc.rights.allowed_use.as_str(),
                            doc.rights.redistribution.as_str()
                        ),
                    );
                }
                if doc.split == Split::CptTrain && doc.rights.allowed_use != AllowedUse::CptTraining
                {
                    add_issue(
                        &mut errors,
                        "allowed_use_split_conflict",
                        doc_id,
                        format!(
                            "cpt_train split conflicts with allowed_use={}",
                            doc.rights.allowed_use.as_str()
                        ),
                    );
                }
                if doc.evidence.source_fact_check.status == ReviewStatus::Verified
                    && doc.evidence.independent_review.status == ReviewStatus::Verified
                    && doc.evidence.source_fact_check.reviewer.as_deref()
                        == doc.evidence.independent_review.reviewer.as_deref()
                {
                    add_issue(
                        &mut errors,
                        "reviewer_not_independent",
                        doc_id,
                        "independent review must use a different reviewer than the source fact check"
                            .to_string(),
                    );
                }
                if let Some(generator) = doc.origin.generator.as_deref() {
                    let self_reviewed = [
                        doc.evidence.source_fact_check.reviewer.as_deref(),
                        doc.evidence.independent_review.reviewer.as_deref(),
                        doc.evidence.professional_review.reviewer.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|reviewer| reviewer.eq_ignore_ascii_case(generator));
                    if self_reviewed {
                        add_issue(
                            &mut errors,
                            "self_graded_draft_not_quarantined",
                            doc_id,
                            "reviewer matches generator; self-graded drafts must be quarantined"
                                .to_string(),
                        );
                    }
                }
            }
            VerificationStatus::Quarantined => {
                if doc.verification.quarantine_reasons.is_empty() {
                    add_issue(
                        &mut errors,
                        "quarantine_reasons_missing",
                        doc_id,
                        "quarantined documents must name at least one quarantine reason"
                            .to_string(),
                    );
                }
            }
            VerificationStatus::Pending => {
                if !doc.verification.quarantine_reasons.is_empty() {
                    add_issue(
                        &mut errors,
                        "quarantine_reasons_on_pending",
                        doc_id,
                        "pending documents must not carry quarantine reasons".to_string(),
                    );
                }
            }
        }
    }

    // Pass 2: lineage references, cycles, chunks, chunk boundaries, and
    // source-family/work consistency.
    let known: HashSet<&str> = ids
        .keys()
        .copied()
        .chain(work_indices.keys().copied())
        .collect();
    let mut lineage_edges: HashMap<usize, Vec<usize>> = HashMap::new();
    for (index, doc) in manifest.documents.iter().enumerate() {
        let id = doc.document_id.as_str();
        let doc_id = Some(id);
        let mut edges = Vec::new();
        for (position, reference) in doc.lineage.iter().enumerate() {
            if reference.trim().is_empty() {
                add_issue(
                    &mut errors,
                    "invalid_field",
                    doc_id,
                    format!("lineage[{position}] must be nonblank"),
                );
                continue;
            }
            if reference == id {
                add_issue(
                    &mut errors,
                    "lineage_cycle",
                    doc_id,
                    "lineage must not reference the document itself".to_string(),
                );
            } else if !known.contains(reference.as_str()) {
                add_issue(
                    &mut errors,
                    "unknown_lineage_reference",
                    doc_id,
                    format!("lineage[{position}] references unknown source {reference}"),
                );
            } else if let Some(&target) = ids.get(reference.as_str()) {
                edges.push(target);
            }
        }
        lineage_edges.insert(index, edges);

        if let Some(parent_id) = doc.parent_document_id.as_deref() {
            match ids.get(parent_id).copied() {
                None => add_issue(
                    &mut errors,
                    "chunk_parent_missing",
                    doc_id,
                    format!("parent_document_id {parent_id} does not exist"),
                ),
                Some(parent_index) if parent_index == index => add_issue(
                    &mut errors,
                    "chunk_parent_invalid",
                    doc_id,
                    "a chunk cannot be its own parent".to_string(),
                ),
                Some(parent_index) => {
                    let parent = &manifest.documents[parent_index];
                    if parent.parent_document_id.is_some() {
                        add_issue(
                            &mut errors,
                            "nested_chunk_not_allowed",
                            doc_id,
                            "parent_document_id must reference a non-chunk document".to_string(),
                        );
                    }
                    if parent.source_work_id != doc.source_work_id
                        || parent.source_family != doc.source_family
                        || parent.split != doc.split
                        || parent.domain != doc.domain
                        || parent.rights.allowed_use != doc.rights.allowed_use
                        || parent.rights.redistribution != doc.rights.redistribution
                    {
                        add_issue(
                            &mut errors,
                            "chunk_conflicts_with_parent",
                            doc_id,
                            "chunk must inherit its parent's source work, source family, split, domain, and permissions"
                                .to_string(),
                        );
                    }
                    if !doc.lineage.iter().any(|item| item == parent_id) {
                        add_issue(
                            &mut errors,
                            "lineage_not_preserved",
                            doc_id,
                            "chunk lineage must include its parent document_id".to_string(),
                        );
                    }
                    for ancestor in &parent.lineage {
                        if !doc.lineage.iter().any(|item| item == ancestor) {
                            add_issue(
                                &mut errors,
                                "lineage_not_preserved",
                                doc_id,
                                format!("chunk lineage is missing upstream ancestor {ancestor}"),
                            );
                        }
                    }
                }
            }
        }

        // Transitive lineage closure through document references.
        for reference in &doc.lineage {
            if let Some(&target) = ids.get(reference.as_str()) {
                for ancestor in &manifest.documents[target].lineage {
                    if !doc.lineage.iter().any(|item| item == ancestor) {
                        add_issue(
                            &mut errors,
                            "lineage_not_preserved",
                            doc_id,
                            format!(
                                "lineage is missing upstream ancestor {ancestor} inherited through {reference}"
                            ),
                        );
                    }
                }
            }
        }
    }
    // Cycle detection over document-id lineage edges.
    let mut visit_state = vec![0u8; manifest.documents.len()];
    fn visit(index: usize, edges: &HashMap<usize, Vec<usize>>, states: &mut [u8]) -> bool {
        match states[index] {
            1 => return true,
            2 => return false,
            _ => {}
        }
        states[index] = 1;
        if let Some(next) = edges.get(&index) {
            for &target in next {
                if visit(target, edges, states) {
                    return true;
                }
            }
        }
        states[index] = 2;
        false
    }
    for index in 0..manifest.documents.len() {
        if visit(index, &lineage_edges, &mut visit_state) {
            add_issue(
                &mut errors,
                "lineage_cycle",
                Some(manifest.documents[index].document_id.as_str()),
                "source lineage contains a cycle".to_string(),
            );
        }
    }

    // Same source work -> one source family.
    for (work, indices) in &work_indices {
        let first = &manifest.documents[indices[0]];
        for &index in indices.iter().skip(1) {
            let other = &manifest.documents[index];
            if other.source_family != first.source_family {
                add_issue(
                    &mut errors,
                    "source_family_inconsistent",
                    Some(other.document_id.as_str()),
                    format!(
                        "source_work_id {work} appears with source_family {} and {}",
                        first.source_family, other.source_family
                    ),
                );
            }
        }
    }
    // Same source family -> consistent split and permissions.
    for (family, indices) in &family_indices {
        let first = &manifest.documents[indices[0]];
        for &index in indices.iter().skip(1) {
            let other = &manifest.documents[index];
            if other.split != first.split {
                add_issue(
                    &mut errors,
                    "conflicting_split",
                    Some(other.document_id.as_str()),
                    format!(
                        "source_family {family} appears in both {} and {}",
                        first.split.as_str(),
                        other.split.as_str()
                    ),
                );
            }
            if other.rights.allowed_use != first.rights.allowed_use
                || other.rights.redistribution != first.rights.redistribution
            {
                add_issue(
                    &mut errors,
                    "conflicting_permissions",
                    Some(other.document_id.as_str()),
                    format!(
                        "source_family {family} has conflicting permissions: ({} / {}) vs ({} / {})",
                        first.rights.allowed_use.as_str(),
                        first.rights.redistribution.as_str(),
                        other.rights.allowed_use.as_str(),
                        other.rights.redistribution.as_str()
                    ),
                );
            }
        }
    }

    // Pass 3: content files, normalization, digests, tokens, and eligibility.
    let mut analyzed = Vec::with_capacity(manifest.documents.len());
    let mut by_domain: BTreeMap<Domain, (u64, u64)> = BTreeMap::new();
    let mut eligible_documents = 0u64;
    let mut eligible_tokens = 0u64;
    let mut eligible_loss_tokens = 0u64;
    let mut overlap_docs: Vec<OverlapDoc<'_>> = Vec::new();
    let mut document_reports = Vec::with_capacity(manifest.documents.len());
    let mut computed_exclusions: Vec<ExclusionRecord> = Vec::new();

    for (index, doc) in manifest.documents.iter().enumerate() {
        let id = doc.document_id.as_str();
        let doc_id = Some(id);
        let mut normalized_content = String::new();
        let mut actual_tokens: Option<u64> = None;
        let mut actual_digest: Option<String> = None;
        let mut content_ok = false;
        let mut digest_ok = false;
        let mut tokens_ok = false;

        match safe_content_bytes(base_dir, &doc.content_path) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => {
                    content_ok = true;
                    normalized_content = normalize_content(&text);
                    let digest = sha256_hex(normalized_content.as_bytes());
                    let tokens = token_count(&normalized_content);
                    actual_digest = Some(digest.clone());
                    actual_tokens = Some(tokens);
                    digest_ok = doc.normalized_content_sha256 == digest;
                    if !digest_ok {
                        add_issue(
                            &mut errors,
                            "normalized_digest_mismatch",
                            doc_id,
                            format!(
                                "normalized_content_sha256 does not match normalized content (expected {digest})"
                            ),
                        );
                    }
                    tokens_ok = doc.token_count == tokens;
                    if !tokens_ok {
                        add_issue(
                            &mut errors,
                            "token_count_mismatch",
                            doc_id,
                            format!(
                                "token_count is {} but normalized content has {tokens} tokens under {} revision {}",
                                doc.token_count,
                                manifest.tokenizer.name,
                                manifest.tokenizer.revision
                            ),
                        );
                    }
                    if has_embedded_training_row(&normalized_content) {
                        add_issue(
                            &mut errors,
                            "embedded_training_row",
                            doc_id,
                            "content looks like an SFT or preference row; corpus documents cannot contain training rows".to_string(),
                        );
                    }
                }
                Err(_) => add_issue(
                    &mut errors,
                    "content_not_utf8",
                    doc_id,
                    format!("content file {} is not valid UTF-8", doc.content_path),
                ),
            },
            Err(error) => add_issue(
                &mut errors,
                "content_unreadable",
                doc_id,
                format!("{error:#}"),
            ),
        }

        if !is_lowercase_sha256(&doc.normalized_content_sha256) {
            add_issue(
                &mut errors,
                "invalid_digest_format",
                doc_id,
                "normalized_content_sha256 must be a lowercase SHA-256 hex digest".to_string(),
            );
        }

        let base_gate = base_eligible(doc);
        let grounded = content_ok && digest_ok && tokens_ok;
        let eligible = base_gate && grounded;
        let actual_token_value = actual_tokens.unwrap_or(0);
        let expected_loss = if eligible { actual_token_value } else { 0 };
        if content_ok && doc.loss_bearing_tokens != expected_loss {
            add_issue(
                &mut errors,
                "loss_bearing_tokens_mismatch",
                doc_id,
                format!(
                    "loss_bearing_tokens is {} but expected {expected_loss} for this evidence, rights, and split state",
                    doc.loss_bearing_tokens
                ),
            );
        }

        if eligible {
            eligible_documents += 1;
            eligible_tokens += actual_token_value;
            eligible_loss_tokens += expected_loss;
            let entry = by_domain.entry(doc.domain).or_insert((0, 0));
            entry.0 += actual_token_value;
            entry.1 += expected_loss;
        }

        // Compute exclusion record for every non-eligible document.
        let exclusion = if eligible {
            None
        } else {
            let record = if doc.verification.status == VerificationStatus::Quarantined {
                let reasons = doc
                    .verification
                    .quarantine_reasons
                    .iter()
                    .map(|reason| reason.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                ExclusionRecord {
                    document_id: Some(doc.document_id.clone()),
                    source_work_id: Some(doc.source_work_id.clone()),
                    reason: ExclusionReason::Quarantined,
                    detail: format!("quarantine reasons: {reasons}"),
                }
            } else if doc.verification.status == VerificationStatus::Pending {
                ExclusionRecord {
                    document_id: Some(doc.document_id.clone()),
                    source_work_id: Some(doc.source_work_id.clone()),
                    reason: ExclusionReason::VerificationPending,
                    detail: "verification is pending".to_string(),
                }
            } else if doc.material_type.is_forbidden() {
                ExclusionRecord {
                    document_id: Some(doc.document_id.clone()),
                    source_work_id: Some(doc.source_work_id.clone()),
                    reason: ExclusionReason::ForbiddenMaterial,
                    detail: format!("material_type {}", material_name(doc.material_type)),
                }
            } else if doc.rights.allowed_use != AllowedUse::CptTraining {
                ExclusionRecord {
                    document_id: Some(doc.document_id.clone()),
                    source_work_id: Some(doc.source_work_id.clone()),
                    reason: ExclusionReason::UseNotCptTraining,
                    detail: format!("allowed_use={}", doc.rights.allowed_use.as_str()),
                }
            } else if doc.rights.redistribution != Redistribution::Allowed {
                ExclusionRecord {
                    document_id: Some(doc.document_id.clone()),
                    source_work_id: Some(doc.source_work_id.clone()),
                    reason: ExclusionReason::RedistributionNotAllowed,
                    detail: format!("redistribution={}", doc.rights.redistribution.as_str()),
                }
            } else if doc.split != Split::CptTrain {
                ExclusionRecord {
                    document_id: Some(doc.document_id.clone()),
                    source_work_id: Some(doc.source_work_id.clone()),
                    reason: ExclusionReason::SplitNotCptTraining,
                    detail: format!("split={}", doc.split.as_str()),
                }
            } else if !grounded {
                ExclusionRecord {
                    document_id: Some(doc.document_id.clone()),
                    source_work_id: Some(doc.source_work_id.clone()),
                    reason: ExclusionReason::Other,
                    detail: "content did not verify against the declared digest or token count"
                        .to_string(),
                }
            } else {
                ExclusionRecord {
                    document_id: Some(doc.document_id.clone()),
                    source_work_id: Some(doc.source_work_id.clone()),
                    reason: ExclusionReason::VerificationPending,
                    detail: "required factual, independent, or professional review is not verified"
                        .to_string(),
                }
            };
            computed_exclusions.push(record.clone());
            Some(record)
        };

        let lineage_set: HashSet<&str> = doc.lineage.iter().map(String::as_str).collect();
        overlap_docs.push(OverlapDoc {
            document_id: id,
            source_work_id: doc.source_work_id.as_str(),
            source_family: doc.source_family.as_str(),
            split: doc.split,
            normalized_sha256: actual_digest
                .clone()
                .unwrap_or_else(|| doc.normalized_content_sha256.clone()),
            lineage: lineage_set,
            shingles: if content_ok {
                semantic_shingles(&normalized_content, OVERLAP_POLICY.shingle_size as usize)
            } else {
                BTreeSet::new()
            },
        });
        document_reports.push(DocumentReport {
            document_id: doc.document_id.clone(),
            split: doc.split,
            domain: doc.domain,
            eligible,
            token_count: actual_token_value,
            loss_bearing_tokens: expected_loss,
            normalized_content_sha256: doc.normalized_content_sha256.clone(),
        });
        analyzed.push(AnalyzedDocument {
            document_id: doc.document_id.clone(),
            normalized_content,
            token_count: actual_token_value,
            expected_loss_bearing_tokens: expected_loss,
            eligible,
            exclusion,
        });
        let _ = index;
    }

    // Pass 4: overlap analysis across all documents and splits.
    let overlap = analyze(&overlap_docs);
    for finding in &overlap.findings {
        if finding.severity == OverlapSeverity::Error {
            let code = match finding.kind {
                OverlapKind::ExactDigest => "overlap_exact_digest",
                OverlapKind::SourceFamily => "overlap_source_family",
                OverlapKind::SourceLineage => "overlap_source_lineage",
                OverlapKind::SemanticSimilarity => "overlap_semantic_similarity",
                OverlapKind::SemanticNearThreshold => "overlap_semantic_near_threshold",
            };
            add_issue(
                &mut errors,
                code,
                Some(finding.left_document_id.as_str()),
                format!(
                    "{} vs {}: {}",
                    finding.left_document_id, finding.right_document_id, finding.detail
                ),
            );
        }
    }

    // Exclusions = declared + computed, deterministic order.
    let mut exclusions: Vec<ExclusionRecord> = manifest
        .exclusions
        .iter()
        .map(|exclusion| ExclusionRecord {
            document_id: exclusion.document_id.clone(),
            source_work_id: exclusion.source_work_id.clone(),
            reason: exclusion.reason,
            detail: exclusion.detail.clone(),
        })
        .collect();
    exclusions.extend(computed_exclusions);
    exclusions.sort_by(|left, right| {
        (
            left.document_id.as_deref().unwrap_or(""),
            left.source_work_id.as_deref().unwrap_or(""),
            left.reason.as_str(),
            left.detail.as_str(),
        )
            .cmp(&(
                right.document_id.as_deref().unwrap_or(""),
                right.source_work_id.as_deref().unwrap_or(""),
                right.reason.as_str(),
                right.detail.as_str(),
            ))
    });

    // Coverage gaps = declared + every domain with zero eligible tokens.
    let mut gap_map: BTreeMap<(usize, String), CoverageGap> = BTreeMap::new();
    for gap in &manifest.coverage_gaps {
        gap_map
            .entry((domain_index(gap.domain), gap.detail.clone()))
            .or_insert_with(|| gap.clone());
    }
    for domain in Domain::ALL {
        let has_gap = gap_map
            .keys()
            .any(|(index, _)| *index == domain_index(domain));
        let has_tokens = by_domain.get(&domain).is_some_and(|(_, loss)| *loss > 0);
        if !has_tokens && !has_gap {
            gap_map.insert(
                (
                    domain_index(domain),
                    "no eligible loss-bearing tokens in this offline manifest".to_string(),
                ),
                CoverageGap {
                    domain,
                    detail: "no eligible loss-bearing tokens in this offline manifest".to_string(),
                },
            );
        }
    }
    let coverage_gaps: Vec<CoverageGap> = gap_map.into_values().collect();

    errors.sort_by(|left, right| {
        (
            left.document_id.as_deref().unwrap_or(""),
            left.code.as_str(),
            left.message.as_str(),
        )
            .cmp(&(
                right.document_id.as_deref().unwrap_or(""),
                right.code.as_str(),
                right.message.as_str(),
            ))
    });
    errors.dedup();
    let valid = errors.is_empty();
    let report = ValidationReport {
        schema: REPORT_SCHEMA.to_string(),
        schema_version: REPORT_SCHEMA_VERSION,
        manifest_sha256: manifest_sha256.to_string(),
        corpus_id: manifest.corpus_id.clone(),
        valid,
        tokenizer: manifest.tokenizer.clone(),
        token_policy: TOKENIZER_POLICY_NOTE.to_string(),
        errors,
        documents: document_reports,
        eligible: EligibleSummary {
            document_count: eligible_documents,
            token_count: eligible_tokens,
            loss_bearing_tokens: eligible_loss_tokens,
            by_domain: domain_weights(&by_domain),
        },
        overlap,
        exclusions,
        coverage_gaps,
    };
    ValidationOutcome { report, analyzed }
}

/// A validated manifest together with its exact bytes for handoff replay.
pub struct ValidatedManifest {
    pub loaded: LoadedManifest,
    pub report: ValidationReport,
    pub analyzed: Vec<AnalyzedDocument>,
}

pub fn validate_for_handoff(path: &Path) -> Result<ValidatedManifest> {
    let loaded = load_manifest(path)?;
    let outcome = validate_loaded(&loaded);
    if !outcome.report.valid {
        let summary = outcome
            .report
            .errors
            .iter()
            .take(5)
            .map(|issue| format!("{}: {}", issue.code, issue.message))
            .collect::<Vec<_>>()
            .join("; ");
        bail!(
            "manifest validation failed with {} error(s): {summary}",
            outcome.report.errors.len()
        );
    }
    Ok(ValidatedManifest {
        loaded,
        report: outcome.report,
        analyzed: outcome.analyzed,
    })
}
