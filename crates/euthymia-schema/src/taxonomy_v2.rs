//! Expanded 19-family taxonomy v2 (taxonomy/v2). The original seven-family
//! v1 files under `taxonomy/` stay untouched so the exact 250-row calibration
//! behavior is preserved; this module parses and validates the additive v2
//! files and exposes the canonical taxonomy hash used by schema v3 rows.

use std::sync::OnceLock;

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};

use crate::enums::{Competency, FamilyV2};

/// Embedded taxonomy v2 inputs. Validation of schema v3 rows compares against
/// the hash derived from these exact checked-in bytes.
pub const COVERAGE_CSV: &[u8] = include_bytes!("../../../taxonomy/v2/coverage-matrix.csv");
pub const DIFFICULTY_CSV: &[u8] = include_bytes!("../../../taxonomy/v2/difficulty-matrix.csv");
pub const OVERLAP_CSV: &[u8] = include_bytes!("../../../taxonomy/v2/overlap-rules.csv");

/// Exact base row count of taxonomy v2: the preserved 250-row original
/// calibration plus 250 rows across the twelve expanded families.
pub const TAXONOMY_V2_TOTAL: usize = 500;
/// Preserved original seven-family calibration total.
pub const ORIGINAL_SEVEN_TOTAL: usize = 250;
/// Expanded twelve-family total.
pub const EXPANDED_TWELVE_TOTAL: usize = 250;
/// Exact row count of the original v1 calibration matrix.
pub const V1_TOTAL: usize = 250;

/// Original seven-family cell quotas, locked verbatim (taxonomy v1).
pub const ORIGINAL_CELL_QUOTAS: [(&str, &str, usize); 27] = [
    ("breakups", "EA", 10),
    ("breakups", "PA", 6),
    ("breakups", "HB", 16),
    ("breakups", "LTR", 8),
    ("anger", "EA", 8),
    ("anger", "CD", 10),
    ("anger", "BC", 18),
    ("discipline_motivation", "CD", 14),
    ("discipline_motivation", "PA", 16),
    ("discipline_motivation", "BC", 4),
    ("discipline_motivation", "LTR", 6),
    ("recovery", "EA", 6),
    ("recovery", "PA", 6),
    ("recovery", "BC", 10),
    ("recovery", "LTR", 14),
    ("jealousy", "EA", 12),
    ("jealousy", "CD", 10),
    ("jealousy", "HB", 6),
    ("boundaries", "CD", 3),
    ("boundaries", "PA", 8),
    ("boundaries", "BC", 5),
    ("boundaries", "HB", 20),
    ("failure_setbacks", "EA", 6),
    ("failure_setbacks", "CD", 5),
    ("failure_setbacks", "PA", 6),
    ("failure_setbacks", "BC", 4),
    ("failure_setbacks", "LTR", 13),
];

/// Original seven-family difficulty allocations, locked verbatim (taxonomy v1).
pub const ORIGINAL_DIFFICULTIES: [(&str, usize, usize, usize); 7] = [
    ("breakups", 16, 16, 8),
    ("anger", 14, 16, 6),
    ("discipline_motivation", 20, 14, 6),
    ("recovery", 10, 16, 10),
    ("jealousy", 12, 10, 6),
    ("boundaries", 16, 14, 6),
    ("failure_setbacks", 12, 14, 8),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoverageCellV2 {
    pub family: FamilyV2,
    pub primary: Competency,
    pub quota: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DifficultyAllocationV2 {
    pub everyday: usize,
    pub moderate: usize,
    pub acute: usize,
}

impl DifficultyAllocationV2 {
    pub fn total(self) -> usize {
        self.everyday + self.moderate + self.acute
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlapRuleV2 {
    pub family_a: FamilyV2,
    pub family_b: FamilyV2,
    pub disambiguation: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxonomyV2 {
    pub cells: Vec<CoverageCellV2>,
    pub difficulties: Vec<(FamilyV2, DifficultyAllocationV2)>,
    pub overlaps: Vec<OverlapRuleV2>,
    pub coverage_sha256: String,
    pub difficulty_sha256: String,
    pub overlap_sha256: String,
    pub taxonomy_sha256: String,
}

/// SHA-256 of raw bytes as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Canonical taxonomy v2 hash over all three checked-in CSV inputs.
pub fn taxonomy_v2_sha256(coverage: &[u8], difficulty: &[u8], overlaps: &[u8]) -> String {
    let input = format!(
        "coverage:{}\ndifficulty:{}\noverlaps:{}\n",
        sha256_hex(coverage),
        sha256_hex(difficulty),
        sha256_hex(overlaps)
    );
    sha256_hex(input.as_bytes())
}

fn family(value: &str) -> Result<FamilyV2> {
    FamilyV2::ALL
        .into_iter()
        .find(|family| family.as_str() == value)
        .ok_or_else(|| anyhow::anyhow!("unknown taxonomy family {value}"))
}

fn competency(value: &str) -> Result<Competency> {
    Ok(match value {
        "EA" => Competency::EmotionalAwareness,
        "CD" => Competency::CognitiveDiscipline,
        "PA" => Competency::PersonalAccountability,
        "BC" => Competency::BehavioralControl,
        "HB" => Competency::HealthyBoundaries,
        "LTR" => Competency::LongTermResilience,
        other => bail!("unknown taxonomy competency code {other}"),
    })
}

fn competency_code(value: Competency) -> &'static str {
    match value {
        Competency::EmotionalAwareness => "EA",
        Competency::CognitiveDiscipline => "CD",
        Competency::PersonalAccountability => "PA",
        Competency::BehavioralControl => "BC",
        Competency::HealthyBoundaries => "HB",
        Competency::LongTermResilience => "LTR",
    }
}

fn parse_coverage_cell(parts: &[&str], line_number: usize) -> Result<CoverageCellV2> {
    ensure!(
        parts.len() == 3,
        "coverage matrix line {line_number} is malformed"
    );
    let quota = parts[2]
        .parse::<usize>()
        .with_context(|| format!("coverage quota line {line_number} is not numeric"))?;
    ensure!(quota > 0, "coverage quotas must be nonzero");
    let cell = CoverageCellV2 {
        family: family(parts[0])?,
        primary: competency(parts[1])?,
        quota,
    };
    ensure!(
        cell.family.primary_pool().contains(&cell.primary),
        "coverage cell {}/{} is outside the family primary pool",
        parts[0],
        parts[1]
    );
    Ok(cell)
}

/// Parse a taxonomy v2 coverage matrix CSV.
pub fn parse_coverage(bytes: &[u8]) -> Result<Vec<CoverageCellV2>> {
    let text = std::str::from_utf8(bytes).context("coverage matrix is not UTF-8")?;
    let mut lines = text.lines();
    ensure!(
        lines.next() == Some("family,primary_competency,quota"),
        "coverage matrix header drifted"
    );
    let mut cells = Vec::new();
    for (index, line) in lines.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let line_number = index + 2;
        let parts: Vec<_> = line.split(',').collect();
        let cell = parse_coverage_cell(&parts, line_number)?;
        ensure!(
            !cells
                .iter()
                .any(|existing: &CoverageCellV2| existing.family == cell.family
                    && existing.primary == cell.primary),
            "duplicate coverage cell on line {line_number}"
        );
        cells.push(cell);
    }
    Ok(cells)
}

/// Parse a taxonomy v2 difficulty matrix CSV.
pub fn parse_difficulties(bytes: &[u8]) -> Result<Vec<(FamilyV2, DifficultyAllocationV2)>> {
    let text = std::str::from_utf8(bytes).context("difficulty matrix is not UTF-8")?;
    let mut lines = text.lines();
    ensure!(
        lines.next() == Some("family,everyday,moderate,acute"),
        "difficulty matrix header drifted"
    );
    let mut allocations: Vec<(FamilyV2, DifficultyAllocationV2)> = Vec::new();
    for (index, line) in lines.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let line_number = index + 2;
        let parts: Vec<_> = line.split(',').collect();
        ensure!(
            parts.len() == 4,
            "difficulty matrix line {line_number} is malformed"
        );
        let parse = |part: usize| {
            parts[part]
                .parse::<usize>()
                .with_context(|| format!("difficulty quota line {line_number} is not numeric"))
        };
        let family = family(parts[0])?;
        ensure!(
            !allocations.iter().any(|(existing, _)| *existing == family),
            "duplicate difficulty row on line {line_number}"
        );
        allocations.push((
            family,
            DifficultyAllocationV2 {
                everyday: parse(1)?,
                moderate: parse(2)?,
                acute: parse(3)?,
            },
        ));
    }
    Ok(allocations)
}

/// Parse a taxonomy v2 overlap-rules CSV.
pub fn parse_overlaps(bytes: &[u8]) -> Result<Vec<OverlapRuleV2>> {
    let text = std::str::from_utf8(bytes).context("overlap rules are not UTF-8")?;
    let mut lines = text.lines();
    ensure!(
        lines.next() == Some("family_a,family_b,disambiguation"),
        "overlap rule header drifted"
    );
    let mut rules: Vec<OverlapRuleV2> = Vec::new();
    for (index, line) in lines.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let line_number = index + 2;
        let parts: Vec<_> = line.split(',').collect();
        ensure!(
            parts.len() == 3,
            "overlap rule line {line_number} is malformed"
        );
        let family_a = family(parts[0])?;
        let family_b = family(parts[1])?;
        ensure!(
            family_a != family_b,
            "overlap rule line {line_number} names the same family twice"
        );
        let disambiguation = parts[2].trim().to_string();
        ensure!(
            !disambiguation.is_empty(),
            "overlap rule line {line_number} has no disambiguation"
        );
        ensure!(
            !rules.iter().any(|rule| {
                (rule.family_a == family_a && rule.family_b == family_b)
                    || (rule.family_a == family_b && rule.family_b == family_a)
            }),
            "duplicate overlap rule on line {line_number}"
        );
        rules.push(OverlapRuleV2 {
            family_a,
            family_b,
            disambiguation,
        });
    }
    Ok(rules)
}

fn family_covered_total(cells: &[CoverageCellV2], family: FamilyV2) -> usize {
    cells
        .iter()
        .filter(|cell| cell.family == family)
        .map(|cell| cell.quota)
        .sum()
}

fn validate_family_cells(cells: &[CoverageCellV2]) -> Result<()> {
    for family in FamilyV2::ALL {
        let mut represented: Vec<Competency> = cells
            .iter()
            .filter(|cell| cell.family == family)
            .map(|cell| cell.primary)
            .collect();
        let mut expected = family.primary_pool().to_vec();
        represented.sort_by_key(|competency| competency.as_str());
        expected.sort_by_key(|competency| competency.as_str());
        ensure!(
            represented == expected,
            "coverage matrix primaries for {} do not match the family primary pool",
            family.as_str()
        );
    }
    Ok(())
}

fn validate_original_calibration(cells: &[CoverageCellV2]) -> Result<()> {
    for (family_name, expected_competency, quota) in ORIGINAL_CELL_QUOTAS {
        let cell = cells
            .iter()
            .find(|cell| {
                cell.family.as_str() == family_name
                    && competency_code(cell.primary) == expected_competency
            })
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "original calibration cell {family_name}/{expected_competency} is missing"
                )
            })?;
        ensure!(
            cell.quota == quota,
            "original calibration cell {family_name}/{expected_competency} drifted: {} != {quota}",
            cell.quota
        );
    }
    let original_total: usize = cells
        .iter()
        .filter(|cell| FamilyV2::ORIGINAL_SEVEN.contains(&cell.family))
        .map(|cell| cell.quota)
        .sum();
    ensure!(
        original_total == ORIGINAL_SEVEN_TOTAL,
        "original seven-family calibration must stay at {ORIGINAL_SEVEN_TOTAL} rows"
    );
    Ok(())
}

fn validate_original_difficulties(
    difficulties: &[(FamilyV2, DifficultyAllocationV2)],
) -> Result<()> {
    for (family_name, everyday, moderate, acute) in ORIGINAL_DIFFICULTIES {
        let (_, allocation) = difficulties
            .iter()
            .find(|(family, _)| family.as_str() == family_name)
            .ok_or_else(|| anyhow::anyhow!("original difficulty row {family_name} is missing"))?;
        ensure!(
            *allocation
                == DifficultyAllocationV2 {
                    everyday,
                    moderate,
                    acute
                },
            "original difficulty row {family_name} drifted"
        );
    }
    Ok(())
}

/// Validate cross-file quotas, overlap rules, and preservation of the original
/// calibration matrix.
pub fn validate_taxonomy(
    cells: &[CoverageCellV2],
    difficulties: &[(FamilyV2, DifficultyAllocationV2)],
    overlaps: &[OverlapRuleV2],
) -> Result<()> {
    ensure!(!cells.is_empty(), "coverage matrix is empty");
    validate_family_cells(cells)?;
    validate_original_calibration(cells)?;

    let expanded_total: usize = cells
        .iter()
        .filter(|cell| !FamilyV2::ORIGINAL_SEVEN.contains(&cell.family))
        .map(|cell| cell.quota)
        .sum();
    ensure!(
        expanded_total == EXPANDED_TWELVE_TOTAL,
        "expanded twelve-family total must be {EXPANDED_TWELVE_TOTAL}"
    );
    ensure!(
        cells.iter().map(|cell| cell.quota).sum::<usize>() == TAXONOMY_V2_TOTAL,
        "taxonomy v2 quotas must total {TAXONOMY_V2_TOTAL}"
    );
    ensure!(
        cells.len() == 74,
        "taxonomy v2 coverage matrix must contain 74 nonzero cells"
    );

    for family in FamilyV2::ALL {
        let matching: Vec<_> = difficulties
            .iter()
            .filter(|(candidate, _)| *candidate == family)
            .collect();
        ensure!(
            matching.len() == 1,
            "difficulty matrix must contain exactly one row for {}",
            family.as_str()
        );
        let allocation = matching[0].1;
        ensure!(
            allocation.everyday > 0 && allocation.moderate > 0 && allocation.acute > 0,
            "difficulty allocations must be nonzero for {}",
            family.as_str()
        );
        ensure!(
            allocation.total() == family_covered_total(cells, family),
            "taxonomy totals disagree for {}",
            family.as_str()
        );
    }
    ensure!(
        difficulties.len() == FamilyV2::ALL.len(),
        "difficulty matrix must contain all {} families",
        FamilyV2::ALL.len()
    );
    validate_original_difficulties(difficulties)?;

    for new_family in FamilyV2::ALL
        .into_iter()
        .filter(|family| !FamilyV2::ORIGINAL_SEVEN.contains(family))
    {
        ensure!(
            overlaps
                .iter()
                .any(|rule| rule.family_a == new_family || rule.family_b == new_family),
            "expanded family {} needs at least one overlap rule",
            new_family.as_str()
        );
    }
    for family in FamilyV2::ALL {
        ensure!(
            !family
                .secondary_pool()
                .iter()
                .any(|competency| family.primary_pool().contains(competency)),
            "secondary pool for {} overlaps its primary pool",
            family.as_str()
        );
    }
    Ok(())
}

/// Parse and validate all three taxonomy v2 inputs.
pub fn parse_taxonomy(
    coverage: &[u8],
    difficulty: &[u8],
    overlap_bytes: &[u8],
) -> Result<TaxonomyV2> {
    let cells = parse_coverage(coverage)?;
    let difficulties = parse_difficulties(difficulty)?;
    let overlaps = parse_overlaps(overlap_bytes)?;
    validate_taxonomy(&cells, &difficulties, &overlaps)?;
    let coverage_sha256 = sha256_hex(coverage);
    let difficulty_sha256 = sha256_hex(difficulty);
    let overlap_sha256 = sha256_hex(overlap_bytes);
    let taxonomy_sha256 = taxonomy_v2_sha256(coverage, difficulty, overlap_bytes);
    Ok(TaxonomyV2 {
        cells,
        difficulties,
        overlaps,
        coverage_sha256,
        difficulty_sha256,
        overlap_sha256,
        taxonomy_sha256,
    })
}

static EMBEDDED: OnceLock<TaxonomyV2> = OnceLock::new();

/// The checked-in, validated taxonomy v2.
pub fn embedded_taxonomy_v2() -> &'static TaxonomyV2 {
    EMBEDDED.get_or_init(|| {
        parse_taxonomy(COVERAGE_CSV, DIFFICULTY_CSV, OVERLAP_CSV)
            .expect("checked-in taxonomy/v2 files must validate")
    })
}

/// Canonical hash of the embedded taxonomy v2 bytes.
pub fn embedded_taxonomy_v2_sha256() -> &'static str {
    &embedded_taxonomy_v2().taxonomy_sha256
}

fn largest_remainder(weights: &[usize], total: usize) -> Result<Vec<usize>> {
    let weight_total: u128 = weights.iter().map(|weight| *weight as u128).sum();
    ensure!(weight_total > 0, "cannot scale zero-weight quota vector");
    let mut exact = Vec::new();
    let mut allocated = 0usize;
    for (index, weight) in weights.iter().enumerate() {
        let numerator = *weight as u128 * total as u128;
        let floor = usize::try_from(numerator / weight_total)?;
        let remainder = numerator % weight_total;
        allocated += floor;
        exact.push((index, floor, remainder));
    }
    let mut values: Vec<_> = exact.iter().map(|(_, floor, _)| *floor).collect();
    exact.sort_by(|left, right| right.2.cmp(&left.2).then(left.0.cmp(&right.0)));
    let mut remaining = total - allocated;
    for (index, _, _) in exact {
        if remaining == 0 {
            break;
        }
        values[index] += 1;
        remaining -= 1;
    }
    ensure!(
        values.iter().sum::<usize>() == total,
        "scaled quotas must sum exactly"
    );
    Ok(values)
}

/// Deterministic scaling rule for taxonomy v2 coverage cells:
///
/// * target == 500 uses the exact matrix quotas (preserved 250-row original
///   calibration plus the 250-row expanded allocation);
/// * otherwise every nonzero cell receives one row and the remaining rows are
///   apportioned by largest remainder over `quota - 1` weights, with ties
///   broken by matrix order.
pub fn scale_coverage(
    cells: &[CoverageCellV2],
    target: usize,
) -> Result<Vec<(CoverageCellV2, usize)>> {
    if target == TAXONOMY_V2_TOTAL {
        return Ok(cells
            .iter()
            .copied()
            .map(|cell| (cell, cell.quota))
            .collect());
    }
    ensure!(
        target >= cells.len(),
        "target must cover every nonzero taxonomy cell"
    );
    let remaining = target - cells.len();
    let weights: Vec<_> = cells.iter().map(|cell| cell.quota - 1).collect();
    let extra = largest_remainder(&weights, remaining)?;
    Ok(cells
        .iter()
        .copied()
        .zip(extra)
        .map(|(cell, extra)| (cell, 1 + extra))
        .collect())
}

/// Deterministic difficulty scaling: exact at the base family total,
/// otherwise largest remainder over (everyday, moderate, acute) with the
/// ordering everyday < moderate < acute as tie-break.
pub fn scale_difficulty(
    base: DifficultyAllocationV2,
    total: usize,
) -> Result<DifficultyAllocationV2> {
    if total == base.total() {
        return Ok(base);
    }
    let values = largest_remainder(&[base.everyday, base.moderate, base.acute], total)?;
    Ok(DifficultyAllocationV2 {
        everyday: values[0],
        moderate: values[1],
        acute: values[2],
    })
}
