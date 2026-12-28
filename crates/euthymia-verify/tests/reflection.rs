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
    check_citations_and_prompts(&dev, &mut prompts);
    check_citations_and_prompts(&held, &mut prompts);
    check_development(&dev);
    check_holdout(&held);
}

fn field<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| panic!("missing or blank field: {key}"))
}

fn check_citations_and_prompts<'a>(rows: &'a [Value], prompts: &mut HashSet<&'a str>) {
    let mut targets = HashSet::new();
    for row in rows {
        assert!(prompts.insert(field(row, "prompt")));
        let rule = field(row, "rule");
        let name = rule.strip_suffix(" @ V0.2.0").unwrap();
        assert!(CONTRACT.contains(&format!("**{name}.**")));
        assert!(RUBRIC.contains(rule));
        targets.insert(name.split_whitespace().next().unwrap());
    }
    assert_eq!(targets, HashSet::from(["§5.4", "§5.5", "§5.6"]));
}

fn check_development(rows: &[Value]) {
    let mut ids = HashSet::new();
    for row in rows {
        serde_json::from_value::<Competency>(row["competency"].clone()).unwrap();
        assert!(ids.insert(field(row, "id")));
        assert!(matches!(field(row, "preferred"), "a" | "b"));
        assert_ne!(field(row, "a"), field(row, "b"));
        field(row, "reason");
        for side in ["a", "b"] {
            assert!(privacy_findings(field(row, "prompt"), field(row, side)).is_empty());
        }
    }
    assert_eq!(ids.len(), 7);
}

fn check_holdout(rows: &[Value]) {
    let mut pairs = HashMap::new();
    let mut skills = HashSet::new();
    for row in rows {
        assert!(privacy_findings(field(row, "prompt"), field(row, "assertion")).is_empty());
        let skill: Competency = serde_json::from_value(row["competency"].clone()).unwrap();
        skills.insert(skill);
        let key = (field(row, "lineage"), skill, field(row, "rule"));
        let arms = pairs.entry(key).or_insert_with(HashSet::new);
        assert!(arms.insert(field(row, "arm")));
    }
    assert_eq!(skills.len(), 6);
    assert_eq!(pairs.len(), 6);
    assert!(pairs.values().all(|arms| arms.len() == 2));
}
