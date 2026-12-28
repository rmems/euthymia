use std::collections::{HashMap, HashSet};
use std::path::Path;

use euthymia_schema::enums::Competency;
use euthymia_verify::admission_content_sha256;
use euthymia_verify::privacy_findings;
use serde_json::Value;

const CONTRACT: &str = include_str!("../../../contract/BEHAVIORAL_CONTRACT.md");
const RUBRIC: &str = include_str!("../../../contract/RUBRIC.V0.2.0.md");

#[test]
fn replay_frozen_inputs_and_preserve_old_rules() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = include_str!("../../../contract/V0.2.0.sha256");
    assert_eq!(manifest.lines().count(), 5);
    for line in manifest.lines() {
        let (expected, path) = line.split_once("  ").unwrap();
        let actual = admission_content_sha256(&std::fs::read_to_string(root.join(path)).unwrap());
        assert_eq!(actual, expected, "{path}");
    }
    let old = include_str!("../../../contract/V0.1.0.md");
    let rules = old.split_once("## §1 ").unwrap().1;
    let (through_repair, conformance) = rules.split_once("\n\n---\n\n## §6 ").unwrap();
    assert!(CONTRACT.contains(through_repair));
    assert!(CONTRACT.ends_with(conformance));
}

#[test]
fn paired_cases_are_distinct_and_citable() {
    let dev: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/reflection.v0.2.0.json")).unwrap();
    let held: Vec<Value> =
        serde_json::from_str(include_str!("../../../eval/holdout.v0.2.0.json")).unwrap();
    let mut prompts = HashSet::new();
    let mut pairs = HashMap::new();
    let mut skills = HashSet::new();
    let mut ids = HashSet::new();
    for (rows, development) in [(&dev, true), (&held, false)] {
        let mut targets = HashSet::new();
        for row in rows {
            let field = |key: &str| row[key].as_str().filter(|s| !s.trim().is_empty()).unwrap();
            let prompt = field("prompt");
            assert!(prompts.insert(prompt));
            let skill: Competency = serde_json::from_value(row["competency"].clone()).unwrap();
            let rule = field("rule");
            let name = rule.strip_suffix(" @ V0.2.0").unwrap();
            assert!(CONTRACT.contains(&format!("**{name}.**")));
            assert!(RUBRIC.contains(rule));
            targets.insert(name.split_whitespace().next().unwrap());
            if development {
                assert!(ids.insert(field("id")));
                assert!(matches!(field("preferred"), "a" | "b"));
                assert_ne!(field("a"), field("b"));
                field("reason");
                for side in ["a", "b"] {
                    assert!(privacy_findings(prompt, field(side)).is_empty());
                }
            } else {
                assert!(privacy_findings(prompt, field("assertion")).is_empty());
                skills.insert(skill);
                let arms = pairs
                    .entry((field("lineage"), skill, rule))
                    .or_insert_with(HashSet::new);
                assert!(arms.insert(field("arm")));
            }
        }
        assert_eq!(targets, HashSet::from(["§5.4", "§5.5", "§5.6"]));
    }
    assert_eq!(ids.len(), 7);
    assert_eq!(skills.len(), 6);
    assert_eq!(pairs.len(), 6);
    assert!(pairs.values().all(|arms| arms.len() == 2));
}
