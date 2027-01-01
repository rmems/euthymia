use std::fs;
use std::path::PathBuf;

use euthymia_diversity::{
    AUDIT_REPORT_SCHEMA, CalibrationFixture, Thresholds, audit, run_calibration,
};

fn fixture() -> CalibrationFixture {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("calibration.v1.json");
    serde_json::from_str(&fs::read_to_string(path).expect("fixture readable"))
        .expect("fixture parses")
}

#[test]
fn calibration_fixture_matches_expected_pairs_quarantine_and_review_routes() {
    let fixture = fixture();
    let report = run_calibration(&fixture).unwrap();
    assert_eq!(report.pairs_checked, fixture.expected_pairs.len());
    assert_eq!(
        report.pairs_matched, report.pairs_checked,
        "mismatches: {:?}",
        report.mismatches
    );
    assert!(report.mismatches.is_empty());
    assert!(report.false_positives.is_empty());
    assert!(report.missed_overlaps.is_empty());
    assert!(report.review_routed.is_empty());
    assert_eq!(
        report.quarantine_expected,
        fixture.expected_quarantine.len()
    );
    assert_eq!(report.quarantine_matched, report.quarantine_expected);
    assert!(
        report.quarantine_missing.is_empty(),
        "{:?}",
        report.quarantine_missing
    );
    assert!(
        report.quarantine_unexpected.is_empty(),
        "{:?}",
        report.quarantine_unexpected
    );
    assert_eq!(report.review_matched, report.review_expected);
    assert!(
        report.review_missing.is_empty(),
        "{:?}",
        report.review_missing
    );
    assert_eq!(
        Some(report.template_collapse_flagged),
        fixture.expected_flagged_templates
    );
    assert!(!report.limitations.is_empty());
}

#[test]
fn audit_report_is_deterministic_and_exposes_risk_queues_and_sensitivity() {
    let fixture = fixture();
    let report = audit(&fixture.documents, &fixture.policy).unwrap();
    let again = audit(&fixture.documents, &fixture.policy).unwrap();
    assert_eq!(
        serde_json::to_string(&report).unwrap(),
        serde_json::to_string(&again).unwrap()
    );
    assert_eq!(report.schema, AUDIT_REPORT_SCHEMA);
    assert_eq!(
        report.threshold_sensitivity.len(),
        fixture.policy.sensitivity_scales.len()
    );
    assert!(
        report
            .threshold_sensitivity
            .iter()
            .any(|row| (row.scale - 1.0).abs() < f64::EPSILON)
    );
    assert!(report.risk.review_queue_total >= 3);
    assert!(!report.risk.notes.is_empty());
    assert!(!report.limitations.is_empty());
    assert!(report.risk.pairs_within_threshold_margin >= 1);

    let flagged: Vec<_> = report
        .repetition
        .template_collapse
        .iter()
        .filter(|entry| entry.flagged)
        .collect();
    assert_eq!(flagged.len(), 1);
    assert_eq!(flagged[0].count, 3);
    assert_eq!(flagged[0].example_ids.len(), 3);

    assert_eq!(report.allowed_siblings_total, 1);
    assert_eq!(
        report.allowed_siblings[0].shared_group,
        "card-display-story"
    );
    assert_eq!(
        report
            .lineage
            .finding_counts
            .get("split_cohesion_violation"),
        Some(&2)
    );

    let sims: Vec<f64> = report
        .pairs
        .top_matches
        .iter()
        .map(|item| item.similarity)
        .collect();
    assert!(sims.windows(2).all(|window| window[0] >= window[1]));
    assert!(
        report
            .pairs
            .top_matches
            .iter()
            .any(|item| item.response_similarity > 0.9)
    );

    // Repetition metrics expose exact, normalized, skeleton, and template collapse.
    let overall = &report.repetition.overall;
    assert_eq!(overall.rows, fixture.documents.len());
    assert!(overall.unique_exact < overall.rows);
    assert!(overall.unique_normalized <= overall.unique_exact);
    assert!(overall.unique_skeleton < overall.rows);
    assert!(overall.max_response_template_repetition >= 3);
    assert!(report.repetition.by_lane.contains_key("sft_single_turn"));
    assert!(report.repetition.by_lane.contains_key("evaluation"));
    assert!(report.repetition.by_lane.contains_key("development"));
}

#[test]
fn calibration_exposes_false_positives_and_missed_overlaps_when_thresholds_shift() {
    let mut high = fixture();
    high.policy.thresholds = Thresholds {
        near_duplicate: 0.99,
        review: 0.9,
        template_collapse: 0.08,
    };
    let high_report = run_calibration(&high).unwrap();
    assert!(
        !high_report.missed_overlaps.is_empty(),
        "high thresholds should report missed overlaps: {:?}",
        high_report.missed_overlaps
    );
    assert!(!high_report.mismatches.is_empty());

    let mut low = fixture();
    low.policy.thresholds = Thresholds {
        near_duplicate: 0.05,
        review: 0.02,
        template_collapse: 0.08,
    };
    let low_report = run_calibration(&low).unwrap();
    assert!(
        !low_report.false_positives.is_empty(),
        "low thresholds should report false positives: {:?}",
        low_report.false_positives
    );
}
