use anyhow::{Result, ensure};
use euthymia_schema::enums::{
    Competency, Difficulty, Family, LifeStage, RelationshipContext, Setting,
};
use rand_core::{Rng, SeedableRng};
use rand_pcg::Pcg64;
use serde::Serialize;

use crate::taxonomy::{
    CoverageCell, DifficultyAllocation, Taxonomy, allocation_for, family_order, relationship_pool,
};

const LIFE_STAGES: [LifeStage; 4] = [
    LifeStage::Age18To24,
    LifeStage::Age25To34,
    LifeStage::Age35To49,
    LifeStage::Age50Plus,
];
const SETTINGS: [Setting; 5] = [
    Setting::Home,
    Setting::Work,
    Setting::Social,
    Setting::Online,
    Setting::Public,
];

#[derive(Debug, Clone, Serialize)]
pub struct CellPlan {
    pub family: String,
    pub primary_competency: String,
    pub base_quota: usize,
    pub planned_candidates: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DifficultyPlan {
    pub everyday: usize,
    pub moderate: usize,
    pub acute: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct FamilyPlan {
    pub family: String,
    pub total: usize,
    pub persona_cap_per_axis_value: usize,
    pub difficulties: DifficultyPlan,
    pub cells: Vec<CellPlan>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CampaignPlanReport {
    pub schema: String,
    pub target_candidates: usize,
    pub batch_size: usize,
    pub batch_count: usize,
    pub taxonomy_sha256: String,
    pub scaling_rule: String,
    pub families: Vec<FamilyPlan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotBlueprint {
    pub index: usize,
    pub family: Family,
    pub primary: Competency,
    pub difficulty: Difficulty,
    pub life_stage: LifeStage,
    pub relationship_context: RelationshipContext,
    pub setting: Setting,
    pub family_serial: usize,
}

impl SlotBlueprint {
    pub fn scenario_id(&self) -> String {
        let serial = if self.family_serial < 900 {
            self.family_serial
        } else {
            self.family_serial + 100
        };
        format!("eu-{}-{serial:03}", self.family.id_code())
    }

    pub fn teacher_scenario_id(&self) -> String {
        format!(
            "eu-{}-{:06}",
            self.family.id_code(),
            500_000 + self.family_serial
        )
    }

    pub fn task_id(&self, campaign_id: &str) -> String {
        format!("task-{}-{:06}", &campaign_id[..12], self.index + 1)
    }

    pub fn lineage_id(&self) -> String {
        format!(
            "lin-{}-{}-{:06}",
            self.family.id_code(),
            self.primary.as_str().replace('_', "-"),
            self.family_serial
        )
    }

    pub fn taxonomy_cell(&self) -> String {
        format!("{}/{}", self.family.as_str(), self.primary.as_str())
    }
}

pub fn batch_count(target: usize, batch_size: usize) -> usize {
    target.div_ceil(batch_size)
}

pub fn batch_id(index: usize) -> String {
    format!("batch-{index:06}")
}

fn random_below(rng: &mut Pcg64, bound: usize) -> usize {
    assert!(bound > 0);
    let bound = bound as u64;
    let threshold = u64::MAX - (u64::MAX % bound);
    loop {
        let value = rng.next_u64();
        if value < threshold {
            return (value % bound) as usize;
        }
    }
}

fn shuffle<T>(values: &mut [T], rng: &mut Pcg64) {
    for index in (1..values.len()).rev() {
        let swap = random_below(rng, index + 1);
        values.swap(index, swap);
    }
}

fn family_rng(seed: u64, family: Family) -> Pcg64 {
    let family_salt = family
        .id_code()
        .bytes()
        .fold(0x9e37_79b9_7f4a_7c15u64, |acc, byte| {
            acc.rotate_left(5) ^ u64::from(byte)
        });
    Pcg64::seed_from_u64(seed ^ family_salt)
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

fn scale_cells(cells: &[CoverageCell], target: usize) -> Result<Vec<(CoverageCell, usize)>> {
    if target == 250 {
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

fn scale_difficulty(base: DifficultyAllocation, total: usize) -> Result<DifficultyPlan> {
    if total == base.total() {
        return Ok(DifficultyPlan {
            everyday: base.everyday,
            moderate: base.moderate,
            acute: base.acute,
        });
    }
    let values = largest_remainder(&[base.everyday, base.moderate, base.acute], total)?;
    Ok(DifficultyPlan {
        everyday: values[0],
        moderate: values[1],
        acute: values[2],
    })
}

pub struct CampaignPlan {
    pub report: CampaignPlanReport,
    scaled_cells: Vec<(CoverageCell, usize)>,
    family_totals: Vec<(Family, usize)>,
    difficulty_plans: Vec<(Family, DifficultyPlan)>,
    seed: u64,
}

fn validate_axis_caps(family: Family, total: usize, cap: usize) -> Result<()> {
    for (axis, width) in [
        ("life_stage", LIFE_STAGES.len()),
        ("relationship_context", relationship_pool(family).len()),
        ("setting", SETTINGS.len()),
    ] {
        let minimum_maximum = total.div_ceil(width);
        ensure!(
            minimum_maximum <= cap,
            "{axis} cap cannot be met for {} with {} rows: minimum possible maximum {} > cap {}",
            family.as_str(),
            total,
            minimum_maximum,
            cap
        );
    }
    Ok(())
}

fn family_report_cells(family_cells: &[(CoverageCell, usize)]) -> Vec<CellPlan> {
    family_cells
        .iter()
        .map(|(cell, count)| CellPlan {
            family: cell.family.as_str().to_string(),
            primary_competency: cell.primary.as_str().to_string(),
            base_quota: cell.quota,
            planned_candidates: *count,
        })
        .collect()
}

pub fn build_plan(
    taxonomy: &Taxonomy,
    target: usize,
    batch_size: usize,
    seed: u64,
) -> Result<CampaignPlan> {
    let scaled_cells = scale_cells(&taxonomy.cells, target)?;
    let mut family_totals = Vec::new();
    let mut difficulty_plans = Vec::new();
    let mut report_families = Vec::new();
    for family in family_order(&taxonomy.cells) {
        let family_cells: Vec<_> = scaled_cells
            .iter()
            .copied()
            .filter(|(cell, _)| cell.family == family)
            .collect();
        let total = family_cells.iter().map(|(_, count)| count).sum::<usize>();
        let base = allocation_for(&taxonomy.difficulties, family)?;
        let difficulty = scale_difficulty(base, total)?;
        let cap = (total * 2).div_ceil(5);
        validate_axis_caps(family, total, cap)?;
        family_totals.push((family, total));
        difficulty_plans.push((family, difficulty.clone()));
        report_families.push(FamilyPlan {
            family: family.as_str().to_string(),
            total,
            persona_cap_per_axis_value: cap,
            difficulties: difficulty,
            cells: family_report_cells(&family_cells),
        });
    }
    let report = CampaignPlanReport {
        schema: "euthymia-campaign-plan-v1".to_string(),
        target_candidates: target,
        batch_size,
        batch_count: batch_count(target, batch_size),
        taxonomy_sha256: taxonomy.taxonomy_sha256.clone(),
        scaling_rule: "250 rows exact; otherwise one per nonzero cell plus largest-remainder proportional scaling of the remaining quota mass".to_string(),
        families: report_families,
    };
    Ok(CampaignPlan {
        report,
        scaled_cells,
        family_totals,
        difficulty_plans,
        seed,
    })
}

fn repeated_shuffled<T: Copy>(values: &[T], total: usize, rng: &mut Pcg64) -> Vec<T> {
    let mut output = Vec::with_capacity(total);
    for index in 0..total {
        output.push(values[index % values.len()]);
    }
    shuffle(&mut output, rng);
    output
}

fn difficulty_sequence(plan: &DifficultyPlan) -> Vec<Difficulty> {
    let mut sequence = Vec::with_capacity(plan.everyday + plan.moderate + plan.acute);
    sequence.extend(std::iter::repeat_n(Difficulty::Everyday, plan.everyday));
    sequence.extend(std::iter::repeat_n(Difficulty::Moderate, plan.moderate));
    sequence.extend(std::iter::repeat_n(Difficulty::Acute, plan.acute));
    sequence
}

#[derive(Clone, Copy)]
struct SlotOverlap {
    family: Family,
    total: usize,
    family_start: usize,
    start: usize,
    end: usize,
}

impl CampaignPlan {
    fn family_slots(&self, family: Family, total: usize) -> Result<Vec<SlotBlueprint>> {
        let mut rng = family_rng(self.seed, family);
        let mut primaries = Vec::with_capacity(total);
        for (cell, count) in &self.scaled_cells {
            if cell.family == family {
                primaries.extend(std::iter::repeat_n(cell.primary, *count));
            }
        }
        shuffle(&mut primaries, &mut rng);
        let difficulty_plan = self
            .difficulty_plans
            .iter()
            .find(|(candidate, _)| *candidate == family)
            .map(|(_, plan)| plan)
            .ok_or_else(|| anyhow::anyhow!("family difficulty plan missing"))?;
        let mut difficulties = difficulty_sequence(difficulty_plan);
        shuffle(&mut difficulties, &mut rng);
        let life_stages = repeated_shuffled(&LIFE_STAGES, total, &mut rng);
        let relationships = repeated_shuffled(relationship_pool(family), total, &mut rng);
        let settings = repeated_shuffled(&SETTINGS, total, &mut rng);
        Ok((0..total)
            .map(|offset| SlotBlueprint {
                index: 0,
                family,
                primary: primaries[offset],
                difficulty: difficulties[offset],
                life_stage: life_stages[offset],
                relationship_context: relationships[offset],
                setting: settings[offset],
                family_serial: offset + 1,
            })
            .collect())
    }

    pub fn slots(&self, start: usize, end: usize) -> Result<Vec<SlotBlueprint>> {
        ensure!(start < end, "slot range must be nonempty");
        ensure!(
            end <= self.report.target_candidates,
            "slot range exceeds campaign target"
        );
        let mut slots = Vec::with_capacity(end - start);
        let mut cursor = 0usize;
        for (family, total) in &self.family_totals {
            let family_start = cursor;
            let family_end = cursor + total;
            slots.extend(self.overlapping_slots(SlotOverlap {
                family: *family,
                total: *total,
                family_start,
                start,
                end,
            })?);
            cursor = family_end;
        }
        slots.sort_by_key(|slot| slot.index);
        ensure!(slots.len() == end - start, "slot range length mismatch");
        Ok(slots)
    }

    fn overlapping_slots(&self, overlap: SlotOverlap) -> Result<Vec<SlotBlueprint>> {
        if overlap.family_start + overlap.total <= overlap.start
            || overlap.family_start >= overlap.end
        {
            return Ok(Vec::new());
        }
        Ok(self
            .family_slots(overlap.family, overlap.total)?
            .into_iter()
            .filter_map(|mut slot| {
                let global_index = overlap.family_start + slot.family_serial - 1;
                (overlap.start..overlap.end)
                    .contains(&global_index)
                    .then(|| {
                        slot.index = global_index;
                        slot
                    })
            })
            .collect())
    }
}
