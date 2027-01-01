//! Taxonomy v2 (19 families) checks: original calibration preservation,
//! expanded coverage, overlap rules, deterministic scaling, and rejection of
//! invalid quota/taxonomy inputs.

use std::fs;
use std::path::{Path, PathBuf};

use euthymia_schema::enums::{Competency, FamilyV2};
use euthymia_schema::taxonomy_v2::{
    COVERAGE_CSV, DIFFICULTY_CSV, ORIGINAL_CELL_QUOTAS, ORIGINAL_DIFFICULTIES,
    ORIGINAL_SEVEN_TOTAL, OVERLAP_CSV, TAXONOMY_V2_TOTAL, embedded_taxonomy_v2,
    embedded_taxonomy_v2_sha256, parse_coverage, parse_difficulties, parse_overlaps,
    parse_taxonomy, scale_coverage, scale_difficulty, validate_taxonomy,
};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("fixture CSV is UTF-8")
}

#[test]
fn embedded_taxonomy_v2_is_valid_and_preserves_original_calibration() {
    let taxonomy = embedded_taxonomy_v2();
    assert_eq!(FamilyV2::ALL.len(), 19);
    assert_eq!(FamilyV2::ORIGINAL_SEVEN.len(), 7);

    let original: usize = taxonomy
        .cells
        .iter()
        .filter(|cell| FamilyV2::ORIGINAL_SEVEN.contains(&cell.family))
        .map(|cell| cell.quota)
        .sum();
    let expanded: usize = taxonomy
        .cells
        .iter()
        .filter(|cell| !FamilyV2::ORIGINAL_SEVEN.contains(&cell.family))
        .map(|cell| cell.quota)
        .sum();
    assert_eq!(original, ORIGINAL_SEVEN_TOTAL);
    assert_eq!(expanded, 250);
    assert_eq!(original + expanded, TAXONOMY_V2_TOTAL);

    // The original seven-family coverage rows and difficulty rows are
    // preserved verbatim from the v1 calibration files.
    let v1_coverage = fs::read(workspace_root().join("taxonomy/coverage-matrix.csv")).unwrap();
    let v2_coverage = COVERAGE_CSV;
    let v1_lines: Vec<_> = text(&v1_coverage).lines().map(str::to_string).collect();
    let v2_lines: Vec<_> = text(v2_coverage).lines().map(str::to_string).collect();
    assert_eq!(v1_lines.len(), 28);
    assert_eq!(&v2_lines[..28], &v1_lines[..]);
    let v1_difficulty = fs::read(workspace_root().join("taxonomy/difficulty-matrix.csv")).unwrap();
    let v1_lines: Vec<_> = text(&v1_difficulty).lines().map(str::to_string).collect();
    let v2_lines: Vec<_> = text(DIFFICULTY_CSV).lines().map(str::to_string).collect();
    assert_eq!(v1_lines.len(), 8);
    assert_eq!(&v2_lines[..8], &v1_lines[..]);
    assert_eq!(ORIGINAL_CELL_QUOTAS.len(), 27);
    assert_eq!(ORIGINAL_DIFFICULTIES.len(), 7);
}

#[test]
fn every_expanded_family_has_coverage_overlap_and_pool_rules() {
    let taxonomy = embedded_taxonomy_v2();
    for family in FamilyV2::ALL {
        assert!(
            taxonomy.cells.iter().any(|cell| cell.family == family),
            "{} has coverage rows",
            family.as_str()
        );
        assert!(
            taxonomy
                .difficulties
                .iter()
                .any(|(candidate, _)| *candidate == family),
            "{} has a difficulty allocation",
            family.as_str()
        );
        for competency in family.secondary_pool() {
            assert!(
                !family.primary_pool().contains(competency),
                "{} secondary pool must not overlap its primary pool",
                family.as_str()
            );
        }
        if !FamilyV2::ORIGINAL_SEVEN.contains(&family) {
            assert!(
                taxonomy
                    .overlaps
                    .iter()
                    .any(|rule| rule.family_a == family || rule.family_b == family),
                "{} has at least one overlap rule",
                family.as_str()
            );
        }
    }

    // Separation decisions keep cognitive discipline and behavioral control as
    // primary targets in the expanded matrix.
    let decision = FamilyV2::DecisionUnderDistress;
    assert!(
        decision
            .primary_pool()
            .contains(&Competency::CognitiveDiscipline)
    );
    assert!(
        decision
            .primary_pool()
            .contains(&Competency::BehavioralControl)
    );
    for primary in [
        Competency::CognitiveDiscipline,
        Competency::BehavioralControl,
    ] {
        let quota: usize = taxonomy
            .cells
            .iter()
            .filter(|cell| cell.family == decision && cell.primary == primary)
            .map(|cell| cell.quota)
            .sum();
        assert!(quota > 0, "decision_under_distress {primary:?} quota");
    }
}

#[test]
fn taxonomy_v2_markdown_documents_every_family_and_rule() {
    let markdown = fs::read_to_string(workspace_root().join("taxonomy/v2/coverage-matrix.md"))
        .expect("taxonomy/v2/coverage-matrix.md exists");
    for family in FamilyV2::ALL {
        assert!(
            markdown.contains(family.as_str()),
            "coverage-matrix.md must document {}",
            family.as_str()
        );
    }
    for needle in [
        "Inclusion boundaries",
        "Exclusion boundaries",
        "Overlap rules",
        "Difficulty quotas",
        "Persona-axis constraints",
        "Scaling rule",
        "Situational distinctions",
        "never diagnoses",
        "without external recognition",
    ] {
        assert!(
            markdown.contains(needle),
            "coverage-matrix.md must mention {needle:?}"
        );
    }
    let overlaps =
        fs::read_to_string(workspace_root().join("taxonomy/v2/overlap-rules.csv")).unwrap();
    assert_eq!(overlaps.as_bytes(), OVERLAP_CSV);
    let taxonomy = embedded_taxonomy_v2();
    assert!(!taxonomy.overlaps.is_empty());
}

#[test]
fn taxonomy_v2_hash_is_stable_and_matches_fixtures() {
    let taxonomy = embedded_taxonomy_v2();
    assert_eq!(taxonomy.taxonomy_sha256, embedded_taxonomy_v2_sha256());
    assert_eq!(
        parse_taxonomy(COVERAGE_CSV, DIFFICULTY_CSV, OVERLAP_CSV)
            .unwrap()
            .taxonomy_sha256,
        taxonomy.taxonomy_sha256
    );
    let fixture = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/valid_sft_v3.jsonl"),
    )
    .unwrap();
    let first: serde_json::Value = serde_json::from_str(fixture.lines().next().unwrap()).unwrap();
    assert_eq!(
        first["provenance"]["taxonomy_sha256"].as_str().unwrap(),
        embedded_taxonomy_v2_sha256()
    );
}

#[test]
fn scaling_rule_is_deterministic_and_exact_at_base() {
    let taxonomy = embedded_taxonomy_v2();
    let exact = scale_coverage(&taxonomy.cells, TAXONOMY_V2_TOTAL).unwrap();
    assert_eq!(exact.len(), taxonomy.cells.len());
    for (cell, count) in exact {
        assert_eq!(count, cell.quota);
    }

    let scaled = scale_coverage(&taxonomy.cells, 1000).unwrap();
    assert_eq!(scaled.iter().map(|(_, count)| count).sum::<usize>(), 1000);
    assert!(scaled.iter().all(|(_, count)| *count >= 1));
    assert_eq!(scaled, scale_coverage(&taxonomy.cells, 1000).unwrap());

    let minimum = scale_coverage(&taxonomy.cells, taxonomy.cells.len()).unwrap();
    assert!(minimum.iter().all(|(_, count)| *count == 1));
    assert!(scale_coverage(&taxonomy.cells, taxonomy.cells.len() - 1).is_err());

    // Original calibration behavior at 250 remains a distinct v1 matrix; the
    // v2 scaling rule is still deterministic at 250.
    let scaled_250 = scale_coverage(&taxonomy.cells, 250).unwrap();
    assert_eq!(
        scaled_250.iter().map(|(_, count)| count).sum::<usize>(),
        250
    );

    let allocation = taxonomy.difficulties[0].1;
    assert_eq!(
        scale_difficulty(allocation, allocation.total()).unwrap(),
        allocation
    );
    let scaled_diff = scale_difficulty(allocation, 101).unwrap();
    assert_eq!(scaled_diff.total(), 101);
    assert_eq!(scaled_diff, scale_difficulty(allocation, 101).unwrap());
}

#[test]
fn invalid_quota_and_overlap_inputs_are_rejected() {
    let coverage = text(COVERAGE_CSV);
    let difficulty = text(DIFFICULTY_CSV);
    let overlaps = text(OVERLAP_CSV);

    // Duplicate coverage cell.
    let duplicate = format!("{coverage}loneliness_isolation,EA,8\n");
    assert!(
        parse_coverage(duplicate.as_bytes())
            .unwrap_err()
            .to_string()
            .contains("duplicate coverage cell")
    );

    // Cell outside the family primary pool.
    let outside = coverage.replace("loneliness_isolation,EA,8\n", "loneliness_isolation,BC,8\n");
    assert!(
        parse_coverage(outside.as_bytes())
            .unwrap_err()
            .to_string()
            .contains("outside the family primary pool")
    );

    // Header drift.
    assert!(parse_coverage(b"family,quota\nbreakups,EA,10\n").is_err());

    // Expanded total drift (the quota no longer totals 250).
    let drifted = coverage.replacen(
        "loneliness_isolation,EA,8\n",
        "loneliness_isolation,EA,9\n",
        1,
    );
    let cells = parse_coverage(drifted.as_bytes()).unwrap();
    let difficulties = parse_difficulties(difficulty.as_bytes()).unwrap();
    let rules = parse_overlaps(overlaps.as_bytes()).unwrap();
    assert!(validate_taxonomy(&cells, &difficulties, &rules).is_err());

    // Original calibration drift is rejected separately.
    let drifted_original = coverage.replacen("breakups,EA,10\n", "breakups,EA,11\n", 1);
    let cells = parse_coverage(drifted_original.as_bytes()).unwrap();
    let error = validate_taxonomy(&cells, &difficulties, &rules).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("original calibration cell breakups/EA drifted")
    );

    // Difficulty totals must match coverage totals.
    let drifted_difficulty = difficulty.replacen(
        "loneliness_isolation,10,10,4",
        "loneliness_isolation,9,10,4",
        1,
    );
    let difficulties = parse_difficulties(drifted_difficulty.as_bytes()).unwrap();
    let cells = parse_coverage(coverage.as_bytes()).unwrap();
    let error = validate_taxonomy(&cells, &difficulties, &rules).unwrap_err();
    assert!(error.to_string().contains("taxonomy totals disagree"));

    // Original difficulty rows stay pinned even when their sum matches.
    let drifted_original_difficulty =
        difficulty.replacen("breakups,16,16,8", "breakups,17,15,8", 1);
    let difficulties = parse_difficulties(drifted_original_difficulty.as_bytes()).unwrap();
    let error = validate_taxonomy(&cells, &difficulties, &rules).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("original difficulty row breakups drifted")
    );

    // Unknown overlap family.
    let unknown = format!("{overlaps}breakups,nope,Some rule.\n");
    assert!(parse_overlaps(unknown.as_bytes()).is_err());

    // Duplicate unordered overlap pair.
    let duplicate_pair = format!("{overlaps}grief_loss,breakups,Reversed duplicate.\n");
    assert!(
        parse_overlaps(duplicate_pair.as_bytes())
            .unwrap_err()
            .to_string()
            .contains("duplicate overlap rule")
    );

    // Same family named twice.
    assert!(
        parse_overlaps(b"family_a,family_b,disambiguation\nanger,anger,Self overlap.\n").is_err()
    );

    // Missing overlap rule for an expanded family.
    let difficulties = parse_difficulties(difficulty.as_bytes()).unwrap();
    let cells = parse_coverage(coverage.as_bytes()).unwrap();
    let trimmed_rules: String = overlaps
        .lines()
        .filter(|line| !line.contains("social_rejection"))
        .map(|line| format!("{line}\n"))
        .collect();
    let rules = parse_overlaps(trimmed_rules.as_bytes()).unwrap();
    let error = validate_taxonomy(&cells, &difficulties, &rules).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("needs at least one overlap rule")
    );

    // Original calibrated inputs still parse together.
    assert!(parse_taxonomy(COVERAGE_CSV, DIFFICULTY_CSV, OVERLAP_CSV).is_ok());
}
