use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use euthymia_schema::enums::{Competency, Family, RelationshipContext};

use crate::{GenerationConfig, sha256_hex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoverageCell {
    pub family: Family,
    pub primary: Competency,
    pub quota: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DifficultyAllocation {
    pub everyday: usize,
    pub moderate: usize,
    pub acute: usize,
}

impl DifficultyAllocation {
    pub fn total(self) -> usize {
        self.everyday + self.moderate + self.acute
    }
}

#[derive(Debug, Clone)]
pub struct Taxonomy {
    pub cells: Vec<CoverageCell>,
    pub difficulties: Vec<(Family, DifficultyAllocation)>,
    pub coverage_sha256: String,
    pub difficulty_sha256: String,
    pub taxonomy_sha256: String,
}

fn family(value: &str) -> Result<Family> {
    Ok(match value {
        "breakups" => Family::Breakups,
        "anger" => Family::Anger,
        "discipline_motivation" => Family::DisciplineMotivation,
        "recovery" => Family::Recovery,
        "jealousy" => Family::Jealousy,
        "boundaries" => Family::Boundaries,
        "failure_setbacks" => Family::FailureSetbacks,
        other => bail!("unknown taxonomy family {other}"),
    })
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

fn read_bounded(path: &Path, label: &str, limit: usize) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("{label} {} does not exist", path.display()))?;
    ensure!(metadata.is_file(), "{label} must be a regular file");
    ensure!(
        metadata.len() <= limit as u64,
        "{label} exceeds {limit} bytes"
    );
    fs::read(path).with_context(|| format!("failed to read {label} {}", path.display()))
}

fn parse_coverage_cell(parts: &[&str], index: usize) -> Result<CoverageCell> {
    let quota = parts[2]
        .parse::<usize>()
        .with_context(|| format!("coverage quota line {} is not numeric", index + 2))?;
    ensure!(quota > 0, "coverage quotas must be nonzero");
    let cell = CoverageCell {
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

fn validate_unique_cell(cells: &[CoverageCell], cell: &CoverageCell) -> Result<()> {
    ensure!(
        !cells
            .iter()
            .any(|existing| { existing.family == cell.family && existing.primary == cell.primary }),
        "duplicate coverage cell"
    );
    Ok(())
}

fn validate_coverage_totals(cells: &[CoverageCell]) -> Result<()> {
    ensure!(
        cells.len() == 27,
        "coverage matrix must contain 27 nonzero cells"
    );
    ensure!(
        cells.iter().map(|cell| cell.quota).sum::<usize>() == 250,
        "coverage matrix quotas must total 250"
    );
    Ok(())
}

pub fn parse_coverage(bytes: &[u8]) -> Result<Vec<CoverageCell>> {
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
        let parts: Vec<_> = line.split(',').collect();
        ensure!(
            parts.len() == 3,
            "coverage matrix line {} is malformed",
            index + 2
        );
        let cell = parse_coverage_cell(&parts, index)?;
        validate_unique_cell(&cells, &cell)?;
        cells.push(cell);
    }
    validate_coverage_totals(&cells)?;
    Ok(cells)
}

fn parse_difficulty_parts(parts: &[&str], index: usize) -> Result<DifficultyAllocation> {
    let parse = |index_part: usize| {
        parts[index_part]
            .parse::<usize>()
            .with_context(|| format!("difficulty quota line {} is not numeric", index + 2))
    };
    Ok(DifficultyAllocation {
        everyday: parse(1)?,
        moderate: parse(2)?,
        acute: parse(3)?,
    })
}

fn parse_difficulty_line(line: &str, index: usize) -> Result<(Family, DifficultyAllocation)> {
    let parts: Vec<_> = line.split(',').collect();
    ensure!(
        parts.len() == 4,
        "difficulty matrix line {} is malformed",
        index + 2
    );
    Ok((family(parts[0])?, parse_difficulty_parts(&parts, index)?))
}

pub fn parse_difficulties(bytes: &[u8]) -> Result<Vec<(Family, DifficultyAllocation)>> {
    let text = std::str::from_utf8(bytes).context("difficulty matrix is not UTF-8")?;
    let mut lines = text.lines();
    ensure!(
        lines.next() == Some("family,everyday,moderate,acute"),
        "difficulty matrix header drifted"
    );
    let mut allocations = Vec::new();
    for (index, line) in lines.enumerate() {
        if !line.trim().is_empty() {
            allocations.push(parse_difficulty_line(line, index)?);
        }
    }
    ensure!(
        allocations.len() == 7,
        "difficulty matrix must contain all seven families"
    );
    Ok(allocations)
}

pub fn load_taxonomy(config: &GenerationConfig, workspace_root: &Path) -> Result<Taxonomy> {
    let coverage_path = workspace_root.join(&config.taxonomy.coverage_path);
    let difficulty_path = workspace_root.join(&config.taxonomy.difficulty_path);
    let coverage_bytes = read_bounded(&coverage_path, "coverage matrix", 1_048_576)?;
    let difficulty_bytes = read_bounded(&difficulty_path, "difficulty matrix", 1_048_576)?;
    let cells = parse_coverage(&coverage_bytes)?;
    let difficulties = parse_difficulties(&difficulty_bytes)?;
    for family in family_order(&cells) {
        let cell_total: usize = cells
            .iter()
            .filter(|cell| cell.family == family)
            .map(|cell| cell.quota)
            .sum();
        let difficulty_total = allocation_for(&difficulties, family)?.total();
        ensure!(
            cell_total == difficulty_total,
            "taxonomy totals disagree for {}",
            family.as_str()
        );
    }
    let coverage_sha256 = sha256_hex(&coverage_bytes);
    let difficulty_sha256 = sha256_hex(&difficulty_bytes);
    let taxonomy_sha256 = sha256_hex(
        format!("coverage:{coverage_sha256}\ndifficulty:{difficulty_sha256}\n").as_bytes(),
    );
    Ok(Taxonomy {
        cells,
        difficulties,
        coverage_sha256,
        difficulty_sha256,
        taxonomy_sha256,
    })
}

pub fn family_order(cells: &[CoverageCell]) -> Vec<Family> {
    let mut families = Vec::new();
    for cell in cells {
        if !families.contains(&cell.family) {
            families.push(cell.family);
        }
    }
    families
}

pub fn allocation_for(
    allocations: &[(Family, DifficultyAllocation)],
    family: Family,
) -> Result<DifficultyAllocation> {
    allocations
        .iter()
        .find_map(|(candidate, allocation)| (*candidate == family).then_some(*allocation))
        .ok_or_else(|| anyhow::anyhow!("missing difficulty allocation for {}", family.as_str()))
}

pub fn relationship_pool(family: Family) -> &'static [RelationshipContext] {
    use RelationshipContext as R;
    match family {
        Family::Breakups => &[R::ExPartner, R::Friend, R::SelfContext],
        Family::Anger => &[
            R::Coworker,
            R::Friend,
            R::FamilyMember,
            R::AuthorityFigure,
            R::SelfContext,
        ],
        Family::DisciplineMotivation => &[
            R::SelfContext,
            R::Friend,
            R::Coworker,
            R::FamilyMember,
            R::AuthorityFigure,
        ],
        Family::Recovery => &[R::SelfContext, R::Friend, R::FamilyMember, R::Coworker],
        Family::Jealousy => &[R::Partner, R::SelfContext, R::Friend],
        Family::Boundaries => &[
            R::FamilyMember,
            R::Friend,
            R::Coworker,
            R::Partner,
            R::AuthorityFigure,
            R::SelfContext,
        ],
        Family::FailureSetbacks => &[R::SelfContext, R::Coworker, R::AuthorityFigure, R::Friend],
    }
}
