//! Exposed review cases only. No training export or sealed benchmark membership.

use std::collections::HashSet;

use euthymia_schema::enums::{Competency, Family};
use euthymia_schema::validator::{RecordKind, RecordValidator};
use euthymia_verify::privacy_findings;
use serde::Deserialize;

const CASES: &str = include_str!("fixtures/response_contrasts.v1.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    format: String,
    purpose: String,
    contract: String,
    authorship: String,
    cases: Vec<Contrast>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Contrast {
    lineage: String,
    family: Family,
    primary: Competency,
    opening: String,
    reply: String,
    unchanged: Branch,
    changed: Branch,
    question: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Branch {
    update: String,
    target: String,
    reason: String,
}

fn check_text(text: &str) {
    assert!(!text.trim().is_empty());
    assert!(privacy_findings(text, "").is_empty());
}

#[test]
fn decision_changes_have_distinct_evidence_and_cover_all_competencies() {
    let suite: Suite = serde_json::from_str(CASES).unwrap();
    assert_eq!(suite.format, "response-contrasts-v1");
    assert_eq!(suite.purpose, "development_only");
    assert_eq!(suite.contract, "V0.1.0");
    check_text(&suite.authorship);
    assert_eq!(suite.cases.len(), 6);

    let mut lineages = HashSet::new();
    let mut competencies = HashSet::new();
    let mut targets = HashSet::new();
    let mut prompts = HashSet::new();
    for case in &suite.cases {
        check_text(&case.lineage);
        assert!(lineages.insert(case.lineage.trim()));
        assert!(case.family.primary_pool().contains(&case.primary));
        competencies.insert(case.primary);
        check_text(&case.opening);
        check_text(&case.reply);
        check_text(&case.question);
        for branch in [&case.unchanged, &case.changed] {
            check_text(&branch.update);
            check_text(&branch.target);
            check_text(&branch.reason);
            let prompt = (
                case.opening.trim(),
                case.reply.trim(),
                branch.update.trim(),
                case.question.trim(),
            );
            assert!(prompts.insert(prompt), "duplicate history");
            assert!(targets.insert(branch.target.trim()), "duplicate target");
        }
    }
    assert_eq!(competencies.len(), 6);
}

#[test]
fn review_material_is_rejected_by_both_training_validators() {
    let suite: serde_json::Value = serde_json::from_str(CASES).unwrap();
    let cases = suite["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 6);
    let sft = RecordValidator::new(RecordKind::Sft).unwrap();
    let dpo = RecordValidator::new(RecordKind::Dpo).unwrap();
    for case in cases {
        let unchanged = case.get("unchanged").expect("missing unchanged branch");
        let changed = case.get("changed").expect("missing changed branch");
        for item in [case, unchanged, changed] {
            assert!(item.is_object());
            let raw = item.to_string();
            assert!(!sft.validate_line(&raw).is_empty());
            assert!(!dpo.validate_line(&raw).is_empty());

            // Exercise both SFT schemas beyond the missing-version dispatch error.
            for version in [1, 2] {
                let mut tagged = item.clone();
                tagged["schema_version"] = version.into();
                assert!(!sft.validate_line(&tagged.to_string()).is_empty());
            }
        }
    }
}
