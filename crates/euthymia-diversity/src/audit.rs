//! Streaming offline corpus audit: repetition metrics, near-duplicate
//! indexing, contamination quarantine, review queue, and threshold sensitivity.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::features::{DocFeatures, build_features, classify_pair, effective_lineage_id};
use crate::lineage::validate_lineage_groups;
use crate::model::{
    AuditPolicy, DiversityDoc, Lane, LineageFinding, OverlapClass, QuarantineReason, Thresholds,
};
use crate::normalize::long_clauses;

pub const AUDIT_REPORT_SCHEMA: &str = "euthymia-diversity-audit-v1";

pub fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorpusSummary {
    pub documents: usize,
    pub by_lane: BTreeMap<String, usize>,
    pub by_split: BTreeMap<String, usize>,
    pub by_family: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepetitionStats {
    pub rows: usize,
    pub unique_exact: usize,
    pub unique_normalized: usize,
    pub unique_skeleton: usize,
    pub unique_prompts: usize,
    pub unique_responses: usize,
    pub max_exact_repetition: usize,
    pub max_normalized_repetition: usize,
    pub max_skeleton_repetition: usize,
    pub max_response_template_repetition: usize,
    pub response_template_share: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateCollapseEntry {
    pub signature: String,
    pub count: usize,
    pub share: f64,
    pub flagged: bool,
    pub example_ids: Vec<String>,
    pub lanes: BTreeMap<String, usize>,
    pub families: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepeatedPhrase {
    pub phrase: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepetitionReport {
    pub rows: usize,
    pub overall: RepetitionStats,
    pub by_lane: BTreeMap<String, RepetitionStats>,
    pub by_family: BTreeMap<String, RepetitionStats>,
    pub template_collapse: Vec<TemplateCollapseEntry>,
    pub template_collapse_flagged: usize,
    pub repeated_phrases: Vec<RepeatedPhrase>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairMatch {
    pub id_a: String,
    pub id_b: String,
    pub classification: OverlapClass,
    pub similarity: f64,
    pub content_jaccard: f64,
    pub shingle_jaccard: f64,
    pub prompt_similarity: f64,
    pub response_similarity: f64,
    pub dialogue_similarity: Option<f64>,
    pub rejected_similarity: Option<f64>,
    pub facts_similarity: Option<f64>,
    pub coping_actions_similarity: Option<f64>,
    pub emotional_reactions_similarity: Option<f64>,
    pub response_structure_shared: bool,
    pub folded_slots: Vec<String>,
    pub shared_group: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairReport {
    pub evaluated_pairs: usize,
    pub matched_pairs: usize,
    pub counts: BTreeMap<String, usize>,
    pub top_matches: Vec<PairMatch>,
    pub truncated_matches: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuarantineEntry {
    pub id: String,
    pub reasons: Vec<String>,
    pub related_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuarantineReport {
    pub total: usize,
    pub entries: Vec<QuarantineEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewEntry {
    pub id: String,
    pub related_id: String,
    pub code: String,
    pub classification: String,
    pub similarity: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewReport {
    pub total: usize,
    pub entries: Vec<ReviewEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiblingPair {
    pub id_a: String,
    pub id_b: String,
    pub shared_group: String,
    pub split: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LineageReport {
    pub findings: Vec<LineageFinding>,
    pub finding_counts: BTreeMap<String, usize>,
    pub severity_counts: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThresholdSensitivityRow {
    pub scale: f64,
    pub near_duplicate: f64,
    pub review: f64,
    pub counts: BTreeMap<String, usize>,
    pub matched_pairs: usize,
    pub review_pairs: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskReport {
    pub threshold_margin: f64,
    pub pairs_within_threshold_margin: usize,
    pub review_queue_total: usize,
    pub sibling_exempt_pairs: usize,
    pub template_collapse_flagged: usize,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditStats {
    pub documents: usize,
    pub evaluated_pairs: usize,
    pub matched_pairs: usize,
    pub index_bytes_approx: usize,
    pub posting_entries: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditReport {
    pub schema: String,
    pub thresholds: Thresholds,
    pub corpus: CorpusSummary,
    pub repetition: RepetitionReport,
    pub pairs: PairReport,
    pub quarantine: QuarantineReport,
    pub review_queue: ReviewReport,
    pub allowed_siblings: Vec<SiblingPair>,
    pub allowed_siblings_total: usize,
    pub lineage: LineageReport,
    pub threshold_sensitivity: Vec<ThresholdSensitivityRow>,
    pub risk: RiskReport,
    pub stats: AuditStats,
    pub limitations: Vec<String>,
}

pub const LIMITATIONS: &[&str] = &[
    "Semantic similarity is a deterministic lexical proxy over content tokens and word 3-gram shingles; no embedding model, external API, or rights-unreviewed service is consulted.",
    "Superficial-slot folding uses English heuristics and a curated location/date/number lexicon; a name that appears only at a sentence start may not fold.",
    "Structured scenario facts, coping actions, emotional reactions, and dialogue views are reported as supplementary metrics; pair classification is driven by full-text, prompt, and response overlap.",
    "Exact, normalized, structural, and semantic classes are overlapping evidence about text, not proof that two scenarios are behaviorally identical.",
    "Quarantine and review entries are advisory report outputs for human review; this crate never deletes, rewrites, or silently admits documents.",
    "Calibration fixtures measure false-positive and missed-overlap risk on known pairs; they do not establish coverage of every real corpus.",
];

fn taint_docs(docs: &[&DiversityDoc], base: &BTreeSet<String>) -> BTreeSet<String> {
    let mut origin = base.clone();
    let mut tainted_docs = BTreeSet::new();
    loop {
        let mut changed = false;
        for doc in docs {
            if tainted_docs.contains(&doc.id) {
                continue;
            }
            if doc.source_ids.iter().any(|source| origin.contains(source)) {
                tainted_docs.insert(doc.id.clone());
                if origin.insert(doc.id.clone()) {
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    tainted_docs
}

#[derive(Default)]
struct RepAccum {
    rows: usize,
    exact: HashMap<u64, usize>,
    normalized: HashMap<u64, usize>,
    skeleton: HashMap<u64, usize>,
    prompts: HashMap<u64, usize>,
    responses: HashMap<u64, usize>,
}

fn digest_u64(digest: &[u8; 32]) -> u64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    u64::from_le_bytes(bytes)
}

fn bump(map: &mut HashMap<u64, usize>, key: u64) {
    *map.entry(key).or_insert(0) += 1;
}

impl RepAccum {
    fn add(&mut self, features: &DocFeatures) {
        self.rows += 1;
        bump(&mut self.exact, digest_u64(&features.full.exact_sha256));
        bump(
            &mut self.normalized,
            digest_u64(&features.full.normalized_sha256),
        );
        bump(
            &mut self.skeleton,
            digest_u64(&features.full.skeleton_sha256),
        );
        bump(
            &mut self.prompts,
            digest_u64(&features.prompt.normalized_sha256),
        );
        bump(
            &mut self.responses,
            digest_u64(&features.response.normalized_sha256),
        );
    }

    fn finish(self) -> RepetitionStats {
        let max = |map: &HashMap<u64, usize>| map.values().copied().max().unwrap_or(0);
        RepetitionStats {
            rows: self.rows,
            unique_exact: self.exact.len(),
            unique_normalized: self.normalized.len(),
            unique_skeleton: self.skeleton.len(),
            unique_prompts: self.prompts.len(),
            unique_responses: self.responses.len(),
            max_exact_repetition: max(&self.exact),
            max_normalized_repetition: max(&self.normalized),
            max_skeleton_repetition: max(&self.skeleton),
            max_response_template_repetition: 0,
            response_template_share: 0.0,
        }
    }
}

#[derive(Default)]
struct TemplateAccum {
    count: usize,
    ids: Vec<String>,
}

fn family_key(doc: &DiversityDoc) -> String {
    doc.family
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "unassigned".to_string())
}

fn push_review(
    review_map: &mut BTreeMap<(String, String, String), ReviewEntry>,
    id: &str,
    related_id: &str,
    code: &str,
    classification: &str,
    similarity: f64,
) {
    let key = (id.to_string(), related_id.to_string(), code.to_string());
    review_map.entry(key).or_insert_with(|| ReviewEntry {
        id: id.to_string(),
        related_id: related_id.to_string(),
        code: code.to_string(),
        classification: classification.to_string(),
        similarity: round4(similarity),
    });
}

fn push_quarantine(
    quarantine_map: &mut BTreeMap<String, (BTreeSet<QuarantineReason>, BTreeSet<String>)>,
    id: &str,
    reason: QuarantineReason,
    related: Option<&str>,
) {
    let entry = quarantine_map.entry(id.to_string()).or_default();
    entry.0.insert(reason);
    if let Some(related) = related {
        entry.1.insert(related.to_string());
    }
}

fn compare_matches(left: &PairMatch, right: &PairMatch) -> Ordering {
    right
        .similarity
        .partial_cmp(&left.similarity)
        .unwrap_or(Ordering::Equal)
        .then_with(|| left.id_a.cmp(&right.id_a))
        .then_with(|| left.id_b.cmp(&right.id_b))
}

fn insert_top_match(top: &mut Vec<PairMatch>, cap: usize, item: PairMatch, truncated: &mut bool) {
    if top.len() < cap {
        top.push(item);
        top.sort_by(compare_matches);
        return;
    }
    let last = top.last().expect("cap is nonzero");
    if compare_matches(&item, last) == Ordering::Less {
        top.pop();
        top.push(item);
        top.sort_by(compare_matches);
    } else {
        *truncated = true;
    }
}

fn scaled_thresholds(thresholds: &Thresholds, scale: f64) -> Thresholds {
    let near_duplicate = (thresholds.near_duplicate * scale).clamp(0.01, 0.999);
    let review = (thresholds.review * scale).clamp(0.001, near_duplicate);
    Thresholds {
        near_duplicate,
        review,
        template_collapse: thresholds.template_collapse,
    }
}

/// Audit a corpus offline. Documents are processed in stable id order; output
/// is deterministic for the same inputs and policy. Nothing is mutated or
/// deleted.
pub fn audit(docs: &[DiversityDoc], policy: &AuditPolicy) -> Result<AuditReport> {
    let thresholds = policy.thresholds;
    ensure!(
        thresholds.review > 0.0 && thresholds.review <= thresholds.near_duplicate,
        "review threshold must be in (0, near_duplicate]"
    );
    ensure!(
        thresholds.near_duplicate <= 1.0,
        "near_duplicate threshold must be <= 1"
    );
    ensure!(
        thresholds.template_collapse > 0.0 && thresholds.template_collapse <= 1.0,
        "template_collapse threshold must be in (0, 1]"
    );
    let max_entries = policy.max_report_entries.max(1);

    let mut sorted: Vec<&DiversityDoc> = docs.iter().collect();
    sorted.sort_by(|left, right| left.id.cmp(&right.id));
    for window in sorted.windows(2) {
        if window[0].id == window[1].id {
            bail!("duplicate document id {}", window[0].id);
        }
    }

    // Corpus summary.
    let mut by_lane: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_split: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_family: BTreeMap<String, usize> = BTreeMap::new();
    for doc in &sorted {
        *by_lane.entry(doc.lane.as_str().to_string()).or_default() += 1;
        *by_split.entry(doc.split.as_str().to_string()).or_default() += 1;
        *by_family.entry(family_key(doc)).or_default() += 1;
    }

    // Transitive exposed/revoked source closures.
    let mut exposed_base: BTreeSet<String> = policy.exposed_sources.iter().cloned().collect();
    for doc in &sorted {
        if doc.split.is_exposed() || doc.lane == Lane::Development {
            exposed_base.insert(doc.id.clone());
        }
    }
    let exposed_tainted = taint_docs(&sorted, &exposed_base);
    let revoked_base: BTreeSet<String> = policy.revoked_sources.iter().cloned().collect();
    let revoked_tainted = taint_docs(&sorted, &revoked_base);

    let mut quarantine_map: BTreeMap<String, (BTreeSet<QuarantineReason>, BTreeSet<String>)> =
        BTreeMap::new();
    for doc in &sorted {
        let is_dev_origin = doc.split.is_exposed() || doc.lane == Lane::Development;
        if is_dev_origin && !doc.split.is_exposed() {
            push_quarantine(
                &mut quarantine_map,
                &doc.id,
                QuarantineReason::ExposedDevelopmentMaterial,
                None,
            );
        }
        if revoked_tainted.contains(&doc.id) {
            push_quarantine(
                &mut quarantine_map,
                &doc.id,
                QuarantineReason::RevokedSource,
                None,
            );
        }
        if !doc.split.is_exposed() && exposed_tainted.contains(&doc.id) {
            push_quarantine(
                &mut quarantine_map,
                &doc.id,
                QuarantineReason::ExposedSourceDerivative,
                None,
            );
        }
    }

    let mut overall_accum = RepAccum::default();
    let mut lane_accums: BTreeMap<String, RepAccum> = BTreeMap::new();
    let mut family_accums: BTreeMap<String, RepAccum> = BTreeMap::new();
    let mut template_accums: HashMap<String, TemplateAccum> = HashMap::new();
    let mut lane_template_counts: BTreeMap<String, HashMap<String, usize>> = BTreeMap::new();
    let mut family_template_counts: BTreeMap<String, HashMap<String, usize>> = BTreeMap::new();
    let mut phrase_counts: HashMap<String, usize> = HashMap::new();

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for class in [
        OverlapClass::Exact,
        OverlapClass::NormalizedDuplicate,
        OverlapClass::SuperficialVariant,
        OverlapClass::RelatedSibling,
        OverlapClass::NearDuplicate,
        OverlapClass::RepeatedResponseStructure,
        OverlapClass::Review,
        OverlapClass::Distinct,
    ] {
        counts.insert(class.as_str().to_string(), 0);
    }

    let mut sensitivity_rows: Vec<ThresholdSensitivityRow> = policy
        .sensitivity_scales
        .iter()
        .map(|&scale| {
            let scaled = scaled_thresholds(&thresholds, scale);
            let mut row_counts = BTreeMap::new();
            for class in [
                OverlapClass::Exact,
                OverlapClass::NormalizedDuplicate,
                OverlapClass::SuperficialVariant,
                OverlapClass::RelatedSibling,
                OverlapClass::NearDuplicate,
                OverlapClass::RepeatedResponseStructure,
                OverlapClass::Review,
                OverlapClass::Distinct,
            ] {
                row_counts.insert(class.as_str().to_string(), 0);
            }
            ThresholdSensitivityRow {
                scale,
                near_duplicate: round4(scaled.near_duplicate),
                review: round4(scaled.review),
                counts: row_counts,
                matched_pairs: 0,
                review_pairs: 0,
            }
        })
        .collect();

    let mut features_vec: Vec<DocFeatures> = Vec::with_capacity(sorted.len());
    let mut feature_bytes = 0usize;

    let mut exact_map: HashMap<[u8; 32], Vec<u32>> = HashMap::new();
    let mut normalized_map: HashMap<[u8; 32], Vec<u32>> = HashMap::new();
    let mut skeleton_map: HashMap<[u8; 32], Vec<u32>> = HashMap::new();
    let mut prompt_skeleton_map: HashMap<[u8; 32], Vec<u32>> = HashMap::new();
    let mut response_skeleton_map: HashMap<[u8; 32], Vec<u32>> = HashMap::new();
    let mut content_postings: HashMap<u64, Vec<u32>> = HashMap::new();
    let mut lineage_map: HashMap<String, Vec<u32>> = HashMap::new();
    let mut storyline_map: HashMap<String, Vec<u32>> = HashMap::new();

    let mut posting_entries = 0usize;
    let mut evaluated_pairs = 0usize;
    let mut matched_pairs = 0usize;
    let mut top_matches: Vec<PairMatch> = Vec::new();
    let mut truncated_matches = false;
    let mut review_map: BTreeMap<(String, String, String), ReviewEntry> = BTreeMap::new();
    let mut sibling_map: BTreeMap<(String, String), SiblingPair> = BTreeMap::new();
    let mut pairs_within_threshold_margin = 0usize;
    let margin = 0.05f64;

    for doc in &sorted {
        let features = build_features(doc);
        overall_accum.add(&features);
        lane_accums
            .entry(doc.lane.as_str().to_string())
            .or_default()
            .add(&features);
        family_accums
            .entry(family_key(doc))
            .or_default()
            .add(&features);

        if !features.response_template_signature.is_empty() {
            let signature = features.response_template_signature.clone();
            let entry = template_accums.entry(signature.clone()).or_default();
            entry.count += 1;
            if entry.ids.len() < 5 {
                entry.ids.push(doc.id.clone());
            }
            *lane_template_counts
                .entry(doc.lane.as_str().to_string())
                .or_default()
                .entry(signature.clone())
                .or_default() += 1;
            *family_template_counts
                .entry(family_key(doc))
                .or_default()
                .entry(signature)
                .or_default() += 1;
        }
        for clause in long_clauses(&doc.prompt).chain(long_clauses(&doc.response)) {
            *phrase_counts.entry(clause.to_string()).or_default() += 1;
        }

        // Collect candidate prior documents deterministically from shared
        // content tokens; exact and skeleton hash maps cover short rows.
        let mut shared: HashMap<usize, usize> = HashMap::new();
        for hash in &features.full.content {
            if let Some(prior) = content_postings.get(hash) {
                for &prior_index in prior {
                    *shared.entry(prior_index as usize).or_insert(0) += 1;
                }
            }
        }
        let required_content = if features.full.content.len() >= 4 {
            2
        } else if features.full.content.is_empty() {
            0
        } else {
            1
        };
        let mut candidates: BTreeSet<usize> = shared
            .into_iter()
            .filter(|(_, count)| *count >= required_content && required_content > 0)
            .map(|(prior_index, _)| prior_index)
            .collect();
        if let Some(prior) = exact_map.get(&features.full.exact_sha256) {
            candidates.extend(prior.iter().map(|&value| value as usize));
        }
        if let Some(prior) = normalized_map.get(&features.full.normalized_sha256) {
            candidates.extend(prior.iter().map(|&value| value as usize));
        }
        if let Some(prior) = skeleton_map.get(&features.full.skeleton_sha256) {
            candidates.extend(prior.iter().map(|&value| value as usize));
        }
        if let Some(prior) = prompt_skeleton_map.get(&features.prompt.skeleton_sha256) {
            candidates.extend(prior.iter().map(|&value| value as usize));
        }
        if let Some(prior) = response_skeleton_map.get(&features.response.skeleton_sha256) {
            candidates.extend(prior.iter().map(|&value| value as usize));
        }
        let lineage = effective_lineage_id(doc);
        if let Some(prior) = lineage_map.get(&lineage) {
            candidates.extend(prior.iter().map(|&value| value as usize));
        }
        if let Some(storyline) = doc
            .storyline_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            && let Some(prior) = storyline_map.get(storyline)
        {
            candidates.extend(prior.iter().map(|&value| value as usize));
        }

        features_vec.push(features);
        let feature_index = features_vec.len() - 1;
        feature_bytes += features_vec[feature_index].approx_bytes();

        for prior_index in candidates {
            if prior_index >= feature_index {
                continue;
            }
            let left_doc = sorted[prior_index];
            let left_features = &features_vec[prior_index];
            let right_features = &features_vec[feature_index];
            let comparison =
                classify_pair(left_doc, doc, left_features, right_features, &thresholds);
            let class = comparison.classification;
            evaluated_pairs += 1;
            *counts.entry(class.as_str().to_string()).or_default() += 1;

            for row in &mut sensitivity_rows {
                let scaled = scaled_thresholds(&thresholds, row.scale);
                let scaled_comparison =
                    classify_pair(left_doc, doc, left_features, right_features, &scaled);
                let scaled_class = scaled_comparison.classification;
                *row.counts
                    .entry(scaled_class.as_str().to_string())
                    .or_default() += 1;
                if scaled_class != OverlapClass::Distinct {
                    row.matched_pairs += 1;
                }
                if scaled_class == OverlapClass::Review {
                    row.review_pairs += 1;
                }
            }

            let full_similarity = comparison.similarity();
            if (full_similarity - thresholds.near_duplicate).abs() <= margin
                || (full_similarity - thresholds.review).abs() <= margin
            {
                pairs_within_threshold_margin += 1;
            }

            if class != OverlapClass::Distinct {
                matched_pairs += 1;
                let item = PairMatch {
                    id_a: left_doc.id.clone(),
                    id_b: doc.id.clone(),
                    classification: class,
                    similarity: round4(full_similarity),
                    content_jaccard: round4(comparison.full.content_jaccard),
                    shingle_jaccard: round4(comparison.full.shingle_jaccard),
                    prompt_similarity: round4(comparison.prompt.similarity),
                    response_similarity: round4(comparison.response.similarity),
                    dialogue_similarity: comparison
                        .dialogue
                        .present
                        .then(|| round4(comparison.dialogue.similarity)),
                    rejected_similarity: comparison
                        .rejected
                        .present
                        .then(|| round4(comparison.rejected.similarity)),
                    facts_similarity: comparison
                        .facts
                        .present
                        .then(|| round4(comparison.facts.similarity)),
                    coping_actions_similarity: comparison
                        .coping
                        .present
                        .then(|| round4(comparison.coping.similarity)),
                    emotional_reactions_similarity: comparison
                        .emotions
                        .present
                        .then(|| round4(comparison.emotions.similarity)),
                    response_structure_shared: comparison.response_structure_shared,
                    folded_slots: comparison
                        .slots
                        .iter()
                        .map(|slot| slot.as_str().to_string())
                        .collect(),
                    shared_group: comparison.shared_group.clone(),
                };
                insert_top_match(&mut top_matches, max_entries, item, &mut truncated_matches);
            }

            let split_a = left_doc.split;
            let split_b = doc.split;
            let a_train = split_a.is_training();
            let b_train = split_b.is_training();
            if class == OverlapClass::RelatedSibling {
                if split_a == split_b {
                    let key = (left_doc.id.clone(), doc.id.clone());
                    sibling_map.entry(key).or_insert_with(|| SiblingPair {
                        id_a: left_doc.id.clone(),
                        id_b: doc.id.clone(),
                        shared_group: comparison.shared_group.clone().unwrap_or_default(),
                        split: split_a.as_str().to_string(),
                    });
                } else if a_train && !b_train {
                    push_quarantine(
                        &mut quarantine_map,
                        &left_doc.id,
                        QuarantineReason::LineageLeak,
                        Some(&doc.id),
                    );
                } else if b_train && !a_train {
                    push_quarantine(
                        &mut quarantine_map,
                        &doc.id,
                        QuarantineReason::LineageLeak,
                        Some(&left_doc.id),
                    );
                } else {
                    push_review(
                        &mut review_map,
                        &left_doc.id,
                        &doc.id,
                        "lineage_cross_split",
                        class.as_str(),
                        full_similarity,
                    );
                }
            } else if class.is_content_overlap() {
                if a_train && b_train {
                    match class {
                        OverlapClass::Exact | OverlapClass::NormalizedDuplicate => {
                            push_quarantine(
                                &mut quarantine_map,
                                &doc.id,
                                QuarantineReason::DuplicateInTraining,
                                Some(&left_doc.id),
                            );
                        }
                        _ => push_review(
                            &mut review_map,
                            &doc.id,
                            &left_doc.id,
                            "duplicate_in_training",
                            class.as_str(),
                            full_similarity,
                        ),
                    }
                } else if a_train != b_train {
                    let (train_doc, other_doc): (&DiversityDoc, &DiversityDoc) = if a_train {
                        (left_doc, doc)
                    } else {
                        (doc, left_doc)
                    };
                    let reason = if other_doc.split.is_exposed() {
                        QuarantineReason::ExposedSourceDerivative
                    } else {
                        QuarantineReason::HoldoutCollision
                    };
                    push_quarantine(
                        &mut quarantine_map,
                        &train_doc.id,
                        reason,
                        Some(&other_doc.id),
                    );
                } else if split_a != split_b {
                    push_review(
                        &mut review_map,
                        &left_doc.id,
                        &doc.id,
                        "cross_split_overlap",
                        class.as_str(),
                        full_similarity,
                    );
                }
            } else if class == OverlapClass::Review {
                let code = if split_a != split_b {
                    "ambiguous_cross_split_overlap"
                } else {
                    "ambiguous_overlap"
                };
                push_review(
                    &mut review_map,
                    &left_doc.id,
                    &doc.id,
                    code,
                    class.as_str(),
                    full_similarity,
                );
            }
        }

        // Update candidate index after evaluating this document.
        let prior_id = feature_index as u32;
        for hash in &features_vec[feature_index].full.content {
            content_postings.entry(*hash).or_default().push(prior_id);
            posting_entries += 1;
        }
        exact_map
            .entry(features_vec[feature_index].full.exact_sha256)
            .or_default()
            .push(prior_id);
        normalized_map
            .entry(features_vec[feature_index].full.normalized_sha256)
            .or_default()
            .push(prior_id);
        skeleton_map
            .entry(features_vec[feature_index].full.skeleton_sha256)
            .or_default()
            .push(prior_id);
        prompt_skeleton_map
            .entry(features_vec[feature_index].prompt.skeleton_sha256)
            .or_default()
            .push(prior_id);
        response_skeleton_map
            .entry(features_vec[feature_index].response.skeleton_sha256)
            .or_default()
            .push(prior_id);
        lineage_map.entry(lineage).or_default().push(prior_id);
        if let Some(storyline) = doc
            .storyline_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            storyline_map
                .entry(storyline.to_string())
                .or_default()
                .push(prior_id);
        }
    }

    // Finalize repetition reports and template-collapse shares.
    let total_rows = sorted.len();
    let mut template_order: Vec<(&String, &TemplateAccum)> = template_accums.iter().collect();
    template_order.sort_by(|left, right| {
        right
            .1
            .count
            .cmp(&left.1.count)
            .then_with(|| left.0.cmp(right.0))
    });
    let lanes_for = |signature: &str| -> BTreeMap<String, usize> {
        lane_template_counts
            .iter()
            .filter_map(|(lane, counts)| counts.get(signature).map(|count| (lane.clone(), *count)))
            .collect()
    };
    let families_for = |signature: &str| -> BTreeMap<String, usize> {
        family_template_counts
            .iter()
            .filter_map(|(family, counts)| {
                counts.get(signature).map(|count| (family.clone(), *count))
            })
            .collect()
    };
    let mut flagged_entries = Vec::new();
    let mut plain_entries = Vec::new();
    let mut template_collapse_flagged = 0usize;
    for (signature, accum) in &template_order {
        let share = if total_rows == 0 {
            0.0
        } else {
            accum.count as f64 / total_rows as f64
        };
        let flagged = accum.count >= 2 && share >= thresholds.template_collapse;
        if flagged {
            template_collapse_flagged += 1;
        }
        let entry = TemplateCollapseEntry {
            signature: (*signature).clone(),
            count: accum.count,
            share: round4(share),
            flagged,
            example_ids: accum.ids.clone(),
            lanes: lanes_for(signature),
            families: families_for(signature),
        };
        if flagged {
            flagged_entries.push(entry);
        } else if plain_entries.len() < 10 {
            plain_entries.push(entry);
        }
    }
    flagged_entries.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.signature.cmp(&right.signature))
    });
    let mut template_collapse: Vec<TemplateCollapseEntry> =
        flagged_entries.into_iter().take(10).collect();
    if template_collapse.len() < 10 {
        template_collapse.extend(plain_entries.into_iter().take(10 - template_collapse.len()));
    }

    let overall_stats = {
        let mut stats = overall_accum.finish();
        if let Some(accum) = template_accums
            .values()
            .max_by(|left, right| left.count.cmp(&right.count))
        {
            stats.max_response_template_repetition = accum.count;
            stats.response_template_share = if sorted.is_empty() {
                0.0
            } else {
                round4(accum.count as f64 / sorted.len() as f64)
            };
        }
        stats
    };
    let mut by_lane_stats: BTreeMap<String, RepetitionStats> = lane_accums
        .into_iter()
        .map(|(lane, accum)| (lane, accum.finish()))
        .collect();
    let mut by_family_stats: BTreeMap<String, RepetitionStats> = family_accums
        .into_iter()
        .map(|(family, accum)| (family, accum.finish()))
        .collect();
    for (lane, stats) in &mut by_lane_stats {
        let max_count = lane_template_counts
            .get(lane)
            .and_then(|counts| counts.values().copied().max())
            .unwrap_or(0);
        stats.max_response_template_repetition = max_count;
        stats.response_template_share = if stats.rows == 0 {
            0.0
        } else {
            round4(max_count as f64 / stats.rows as f64)
        };
    }
    for (family, stats) in &mut by_family_stats {
        let max_count = family_template_counts
            .get(family)
            .and_then(|counts| counts.values().copied().max())
            .unwrap_or(0);
        stats.max_response_template_repetition = max_count;
        stats.response_template_share = if stats.rows == 0 {
            0.0
        } else {
            round4(max_count as f64 / stats.rows as f64)
        };
    }

    let mut repeated_phrases: Vec<RepeatedPhrase> = phrase_counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(phrase, count)| RepeatedPhrase { phrase, count })
        .collect();
    repeated_phrases.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.phrase.cmp(&right.phrase))
    });
    repeated_phrases.truncate(10);

    let repetition = RepetitionReport {
        rows: sorted.len(),
        overall: overall_stats,
        by_lane: by_lane_stats,
        by_family: by_family_stats,
        template_collapse,
        template_collapse_flagged,
        repeated_phrases,
    };

    // Finalize quarantine and review queues with bounded report entries.
    let quarantine_total = quarantine_map.len();
    let quarantine_entries: Vec<QuarantineEntry> = quarantine_map
        .into_iter()
        .take(max_entries)
        .map(|(id, (reasons, related_ids))| QuarantineEntry {
            id,
            reasons: reasons
                .into_iter()
                .map(|reason| reason.as_str().to_string())
                .collect(),
            related_ids: related_ids.into_iter().collect(),
        })
        .collect();
    let quarantine_answer = QuarantineReport {
        total: quarantine_total,
        entries: quarantine_entries,
        truncated: quarantine_total > max_entries,
    };

    let review_total = review_map.len();
    let review_entries: Vec<ReviewEntry> = review_map
        .into_iter()
        .take(max_entries)
        .map(|(_, entry)| entry)
        .collect();
    let review_queue = ReviewReport {
        total: review_total,
        entries: review_entries,
        truncated: review_total > max_entries,
    };

    let allowed_siblings_total = sibling_map.len();
    let allowed_siblings: Vec<SiblingPair> = sibling_map
        .into_iter()
        .take(max_entries)
        .map(|(_, pair)| pair)
        .collect();

    let findings = validate_lineage_groups(docs, &thresholds);
    let mut finding_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut severity_counts: BTreeMap<String, usize> = BTreeMap::new();
    for finding in &findings {
        *finding_counts
            .entry(finding.code.as_str().to_string())
            .or_default() += 1;
        *severity_counts
            .entry(finding.severity.as_str().to_string())
            .or_default() += 1;
    }
    let lineage = LineageReport {
        findings,
        finding_counts,
        severity_counts,
    };

    let index_bytes_approx = feature_bytes
        + posting_entries * (std::mem::size_of::<u64>() + std::mem::size_of::<u32>() + 8);

    let pairs = PairReport {
        evaluated_pairs,
        matched_pairs,
        counts,
        top_matches,
        truncated_matches,
    };

    let risk = RiskReport {
        threshold_margin: margin,
        pairs_within_threshold_margin,
        review_queue_total: review_total,
        sibling_exempt_pairs: allowed_siblings_total,
        template_collapse_flagged,
        notes: vec![
            "Pairs within the threshold margin are sensitive to cutoff changes; the threshold_sensitivity table shows counts across scaled thresholds.".to_string(),
            "Related siblings sharing lineage or storyline are exempted from duplicate classification; mislabelled lineage could hide an overlap and appears in allowed_siblings for spot checks.".to_string(),
            "Template-collapse flags depend on the configured share threshold and on response frame extraction, which is a heuristic.".to_string(),
            "Unresolved review entries are advisory and require independent human adjudication before any document is admitted or excluded.".to_string(),
        ],
    };

    let stats = AuditStats {
        documents: sorted.len(),
        evaluated_pairs,
        matched_pairs,
        index_bytes_approx,
        posting_entries,
    };

    Ok(AuditReport {
        schema: AUDIT_REPORT_SCHEMA.to_string(),
        thresholds,
        corpus: CorpusSummary {
            documents: sorted.len(),
            by_lane,
            by_split,
            by_family,
        },
        repetition,
        pairs,
        quarantine: quarantine_answer,
        review_queue,
        allowed_siblings,
        allowed_siblings_total,
        lineage,
        threshold_sensitivity: sensitivity_rows,
        risk,
        stats,
        limitations: LIMITATIONS.iter().map(|value| value.to_string()).collect(),
    })
}
