//! Calibration fixtures: known duplicates, near-duplicates, distinct controls,
//! changed-fact siblings, holdout collisions, and revoked sources.

use std::collections::BTreeSet;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::audit::{audit, round4};
use crate::features::{DocFeatures, build_features, classify_pair};
use crate::model::{AuditPolicy, DiversityDoc, OverlapClass, QuarantineReason, Thresholds};

pub const CALIBRATION_SCHEMA: &str = "euthymia-diversity-calibration-v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedPair {
    pub a: String,
    pub b: String,
    pub expected: OverlapClass,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedQuarantine {
    pub id: String,
    pub reason: QuarantineReason,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalibrationFixture {
    pub schema: String,
    pub description: String,
    pub policy: AuditPolicy,
    pub documents: Vec<DiversityDoc>,
    #[serde(default)]
    pub expected_pairs: Vec<ExpectedPair>,
    #[serde(default)]
    pub expected_quarantine: Vec<ExpectedQuarantine>,
    #[serde(default)]
    pub expected_review_ids: Vec<String>,
    #[serde(default)]
    pub expected_flagged_templates: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationMismatch {
    pub a: String,
    pub b: String,
    pub expected: String,
    pub actual: String,
    pub similarity: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationReport {
    pub schema: String,
    pub thresholds: Thresholds,
    pub pairs_checked: usize,
    pub pairs_matched: usize,
    pub mismatches: Vec<CalibrationMismatch>,
    pub false_positives: Vec<CalibrationMismatch>,
    pub missed_overlaps: Vec<CalibrationMismatch>,
    pub review_routed: Vec<CalibrationMismatch>,
    pub quarantine_expected: usize,
    pub quarantine_matched: usize,
    pub quarantine_missing: Vec<String>,
    pub quarantine_unexpected: Vec<String>,
    pub review_expected: usize,
    pub review_matched: usize,
    pub review_missing: Vec<String>,
    pub template_collapse_flagged: usize,
    pub limitations: Vec<String>,
}

fn overlap_like(class: OverlapClass) -> bool {
    class.is_content_overlap() || class.is_linked()
}

fn lookup<'a>(documents: &'a [DiversityDoc], id: &str) -> Result<&'a DiversityDoc> {
    documents
        .iter()
        .find(|doc| doc.id == id)
        .with_context(|| format!("calibration fixture references unknown document id {id}"))
}

/// Run the fixture through the same audit and classifier used on production
/// corpora, and report both false positives and missed overlaps.
pub fn run_calibration(fixture: &CalibrationFixture) -> Result<CalibrationReport> {
    ensure!(
        fixture.schema == CALIBRATION_SCHEMA,
        "unsupported calibration fixture schema {:?}",
        fixture.schema
    );
    if fixture.policy.thresholds.review > fixture.policy.thresholds.near_duplicate {
        bail!("calibration policy thresholds are inverted");
    }
    let report = audit(&fixture.documents, &fixture.policy)?;
    let thresholds = fixture.policy.thresholds;

    let mut feature_by_id: std::collections::BTreeMap<&str, DocFeatures> =
        std::collections::BTreeMap::new();
    for doc in &fixture.documents {
        feature_by_id.insert(doc.id.as_str(), build_features(doc));
    }

    let mut mismatches = Vec::new();
    let mut false_positives = Vec::new();
    let mut missed_overlaps = Vec::new();
    let mut review_routed = Vec::new();
    let mut pairs_matched = 0usize;

    for expected in &fixture.expected_pairs {
        let left_doc = lookup(&fixture.documents, &expected.a)?;
        let right_doc = lookup(&fixture.documents, &expected.b)?;
        let left_features = feature_by_id
            .get(expected.a.as_str())
            .expect("fixture feature built");
        let right_features = feature_by_id
            .get(expected.b.as_str())
            .expect("fixture feature built");
        let comparison = classify_pair(
            left_doc,
            right_doc,
            left_features,
            right_features,
            &thresholds,
        );
        let actual = comparison.classification;
        if actual == expected.expected {
            pairs_matched += 1;
            continue;
        }
        let mismatch = CalibrationMismatch {
            a: expected.a.clone(),
            b: expected.b.clone(),
            expected: expected.expected.as_str().to_string(),
            actual: actual.as_str().to_string(),
            similarity: round4(comparison.similarity()),
        };
        if !overlap_like(expected.expected) && overlap_like(actual) {
            false_positives.push(mismatch.clone());
        } else if overlap_like(expected.expected) {
            if actual == OverlapClass::Review {
                review_routed.push(mismatch.clone());
            } else if !overlap_like(actual) {
                missed_overlaps.push(mismatch.clone());
            }
        }
        mismatches.push(mismatch);
    }

    let actual_quarantine: BTreeSet<(String, String)> = report
        .quarantine
        .entries
        .iter()
        .flat_map(|entry| {
            entry
                .reasons
                .iter()
                .map(move |reason| (entry.id.clone(), reason.clone()))
        })
        .collect();
    let expected_quarantine: BTreeSet<(String, String)> = fixture
        .expected_quarantine
        .iter()
        .map(|item| (item.id.clone(), item.reason.as_str().to_string()))
        .collect();
    let quarantine_matched = expected_quarantine.intersection(&actual_quarantine).count();
    let quarantine_missing: Vec<String> = expected_quarantine
        .difference(&actual_quarantine)
        .map(|(id, reason)| format!("{id}:{reason}"))
        .collect();
    let quarantine_unexpected: Vec<String> = actual_quarantine
        .difference(&expected_quarantine)
        .map(|(id, reason)| format!("{id}:{reason}"))
        .collect();

    let actual_review_ids: BTreeSet<String> = report
        .review_queue
        .entries
        .iter()
        .flat_map(|entry| [entry.id.clone(), entry.related_id.clone()])
        .collect();
    let expected_review = fixture.expected_review_ids.len();
    let review_matched = fixture
        .expected_review_ids
        .iter()
        .filter(|id| actual_review_ids.contains(*id))
        .count();
    let review_missing: Vec<String> = fixture
        .expected_review_ids
        .iter()
        .filter(|id| !actual_review_ids.contains(*id))
        .cloned()
        .collect();

    Ok(CalibrationReport {
        schema: CALIBRATION_SCHEMA.to_string(),
        thresholds,
        pairs_checked: fixture.expected_pairs.len(),
        pairs_matched,
        mismatches,
        false_positives,
        missed_overlaps,
        review_routed,
        quarantine_expected: expected_quarantine.len(),
        quarantine_matched,
        quarantine_missing,
        quarantine_unexpected,
        review_expected: expected_review,
        review_matched,
        review_missing,
        template_collapse_flagged: report.repetition.template_collapse_flagged,
        limitations: vec![
            "Calibration cases are hand-authored offline fixtures; passing them measures known-pair behavior, not full-corpus coverage.".to_string(),
            "False positives and missed overlaps here are observed on fixture pairs; a zero count does not bound error on unseen text.".to_string(),
            "Threshold values remain operator choices; rerun calibration when thresholds or lexical features change.".to_string(),
        ],
    })
}
