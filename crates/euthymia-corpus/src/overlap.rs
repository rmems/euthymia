//! Deterministic overlap checks across corpus documents and splits.
//!
//! Exact digest equality, shared source family/work, shared lineage, and
//! token-shingle Jaccard similarity are evaluated without embeddings or
//! network access. Cross-split conflicts are errors; near-duplicates within
//! one split and scores in the review band are routed to a review queue.

use std::collections::HashSet;

use crate::normalize::jaccard_bps;
use crate::types::{
    OVERLAP_POLICY, OverlapFinding, OverlapKind, OverlapReport, OverlapSeverity, Split,
};

pub struct OverlapDoc<'a> {
    pub document_id: &'a str,
    pub source_work_id: &'a str,
    pub source_family: &'a str,
    pub split: Split,
    pub normalized_sha256: String,
    pub lineage: HashSet<&'a str>,
    pub shingles: std::collections::BTreeSet<String>,
}

pub fn analyze(docs: &[OverlapDoc<'_>]) -> OverlapReport {
    let mut findings = Vec::new();
    for (left_index, left) in docs.iter().enumerate() {
        for right in docs.iter().skip(left_index + 1) {
            let cross_split = left.split != right.split;
            let exact = left.normalized_sha256 == right.normalized_sha256;
            if exact {
                findings.push(OverlapFinding {
                    kind: OverlapKind::ExactDigest,
                    severity: OverlapSeverity::Error,
                    left_document_id: left.document_id.to_string(),
                    right_document_id: right.document_id.to_string(),
                    cross_split,
                    jaccard_bps: None,
                    detail: format!(
                        "identical normalized content digest {}{}",
                        left.normalized_sha256,
                        if cross_split {
                            " across different splits"
                        } else {
                            ""
                        }
                    ),
                });
            }

            if (left.source_family == right.source_family
                || left.source_work_id == right.source_work_id)
                && cross_split
            {
                findings.push(OverlapFinding {
                    kind: OverlapKind::SourceFamily,
                    severity: OverlapSeverity::Error,
                    left_document_id: left.document_id.to_string(),
                    right_document_id: right.document_id.to_string(),
                    cross_split,
                    jaccard_bps: None,
                    detail: format!(
                        "shared source family/work appears in both {} and {}",
                        left.split.as_str(),
                        right.split.as_str()
                    ),
                });
            }

            let lineage_overlap = left.lineage.contains(right.document_id)
                || right.lineage.contains(left.document_id)
                || left.lineage.iter().any(|item| right.lineage.contains(item));
            if lineage_overlap && cross_split {
                findings.push(OverlapFinding {
                    kind: OverlapKind::SourceLineage,
                    severity: OverlapSeverity::Error,
                    left_document_id: left.document_id.to_string(),
                    right_document_id: right.document_id.to_string(),
                    cross_split,
                    jaccard_bps: None,
                    detail: format!(
                        "shared source lineage appears in both {} and {}",
                        left.split.as_str(),
                        right.split.as_str()
                    ),
                });
            }

            if exact {
                continue;
            }
            let score = jaccard_bps(&left.shingles, &right.shingles);
            if score >= OVERLAP_POLICY.semantic_threshold_bps {
                findings.push(OverlapFinding {
                    kind: OverlapKind::SemanticSimilarity,
                    severity: if cross_split {
                        OverlapSeverity::Error
                    } else {
                        OverlapSeverity::Review
                    },
                    left_document_id: left.document_id.to_string(),
                    right_document_id: right.document_id.to_string(),
                    cross_split,
                    jaccard_bps: Some(score),
                    detail: if cross_split {
                        format!(
                            "token-shingle Jaccard {score} bps meets rejection threshold {} bps across {} and {}",
                            OVERLAP_POLICY.semantic_threshold_bps,
                            left.split.as_str(),
                            right.split.as_str()
                        )
                    } else {
                        format!(
                            "near-duplicate within {} at {score} bps routed to independent review",
                            left.split.as_str()
                        )
                    },
                });
            } else if score >= OVERLAP_POLICY.review_band_bps {
                findings.push(OverlapFinding {
                    kind: OverlapKind::SemanticNearThreshold,
                    severity: OverlapSeverity::Review,
                    left_document_id: left.document_id.to_string(),
                    right_document_id: right.document_id.to_string(),
                    cross_split,
                    jaccard_bps: Some(score),
                    detail: format!(
                        "Jaccard {score} bps is below rejection threshold {} bps; threshold-sensitivity review",
                        OVERLAP_POLICY.semantic_threshold_bps
                    ),
                });
            }
        }
    }

    findings.sort_by(|left, right| {
        (
            left.left_document_id.as_str(),
            left.right_document_id.as_str(),
            left.kind.as_str(),
            left.detail.as_str(),
        )
            .cmp(&(
                right.left_document_id.as_str(),
                right.right_document_id.as_str(),
                right.kind.as_str(),
                right.detail.as_str(),
            ))
    });
    let error_count = findings
        .iter()
        .filter(|finding| finding.severity == OverlapSeverity::Error)
        .count() as u32;
    let review_count = findings.len() as u32 - error_count;
    OverlapReport {
        policy: OVERLAP_POLICY,
        findings,
        error_count,
        review_count,
    }
}
