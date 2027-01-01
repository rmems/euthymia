use std::collections::{BTreeMap, HashSet};

use anyhow::{Result, ensure};
use euthymia_schema::enums::{
    Competency, Family, GenerationSurface, GeneratorKind, LifeStage, RelationshipContext, Setting,
    VerificationStatus,
};
use euthymia_schema::records::{
    ContractVersion, ProvenanceV2, SchemaVersionV2, SftRecordV2, VerificationResult,
};
use euthymia_schema::validate::canonical_record_content_sha256;
use euthymia_schema::validator::{RecordKind, RecordValidator};
use euthymia_verify::{lexical_critical_failure, privacy_findings};
use rand_core::{Rng, SeedableRng};
use rand_pcg::Pcg64;
use serde_json::{Value, json};

use crate::campaign::{BatchState, LaneStatus, normalized_text_hash, register_content_hash};
use crate::plan::SlotBlueprint;

pub use crate::procedural_diversity::diversity_report;
use crate::taxonomy::{Taxonomy, family_order};
use crate::{GenerationConfig, TemplateVersion, template_v2, text};

pub(crate) fn slot_rng(seed: u64, slot_index: usize) -> Pcg64 {
    Pcg64::seed_from_u64(seed ^ (slot_index as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

fn next_index(rng: &mut Pcg64, len: usize) -> usize {
    (rng.next_u64() as usize) % len
}

fn secondary_competencies(family: Family, primary: Competency, rng: &mut Pcg64) -> Vec<Competency> {
    let mut pool: Vec<_> = family
        .secondary_pool()
        .iter()
        .copied()
        .filter(|competency| *competency != primary)
        .collect();
    if pool.is_empty() {
        return Vec::new();
    }
    let wanted = next_index(rng, 3).min(pool.len());
    let mut selected = Vec::new();
    for _ in 0..wanted {
        let index = next_index(rng, pool.len());
        selected.push(pool.remove(index));
    }
    selected
}

pub fn deterministic_secondary_competencies(
    slot: &SlotBlueprint,
    seed: u64,
    domain: u64,
) -> Vec<Competency> {
    let mut rng = slot_rng(seed ^ domain, slot.index);
    secondary_competencies(slot.family, slot.primary, &mut rng)
}

const TRIGGER_CHOICES: &[(Family, RelationshipContext, &[usize])] = &[
    (Family::Anger, RelationshipContext::Coworker, &[0, 5]),
    (Family::Anger, RelationshipContext::Friend, &[1, 3]),
    (Family::Anger, RelationshipContext::FamilyMember, &[1, 2]),
    (Family::Anger, RelationshipContext::AuthorityFigure, &[4]),
    (Family::Anger, RelationshipContext::SelfContext, &[1, 5]),
    (
        Family::Boundaries,
        RelationshipContext::FamilyMember,
        &[0, 3, 4],
    ),
    (Family::Boundaries, RelationshipContext::Friend, &[2, 3, 4]),
    (Family::Boundaries, RelationshipContext::Coworker, &[1, 4]),
    (Family::Boundaries, RelationshipContext::Partner, &[3, 4]),
    (
        Family::Boundaries,
        RelationshipContext::AuthorityFigure,
        &[5],
    ),
    (Family::Boundaries, RelationshipContext::SelfContext, &[4]),
    (
        Family::Jealousy,
        RelationshipContext::Partner,
        &[0, 1, 3, 4, 5],
    ),
    (Family::Jealousy, RelationshipContext::Friend, &[2]),
    (Family::Jealousy, RelationshipContext::SelfContext, &[2, 5]),
    (
        Family::FailureSetbacks,
        RelationshipContext::Coworker,
        &[0, 1, 3, 5],
    ),
    (
        Family::FailureSetbacks,
        RelationshipContext::AuthorityFigure,
        &[1, 2, 5],
    ),
    (
        Family::FailureSetbacks,
        RelationshipContext::Friend,
        &[3, 4],
    ),
    (
        Family::FailureSetbacks,
        RelationshipContext::SelfContext,
        &[0, 2, 4, 5],
    ),
];

fn trigger_index_for(family: Family, context: RelationshipContext, rng: &mut Pcg64) -> usize {
    let choices = TRIGGER_CHOICES
        .iter()
        .find(|(choice_family, choice_context, _)| {
            *choice_family == family && *choice_context == context
        })
        .map(|(_, _, choices)| *choices)
        .unwrap_or(&[0, 1, 2, 3, 4, 5]);
    choices[next_index(rng, choices.len())]
}

#[derive(Debug, Clone, Copy)]
pub struct PromptVariation {
    pub trigger_index: usize,
    pub angle: usize,
    pub pattern: text::PatternFacts,
}

fn recurrence_count_width(duration_days: usize) -> usize {
    match duration_days {
        3..=6 => 1,
        7..=13 => 2,
        14..=27 => 3,
        28..=55 => 4,
        _ => 5,
    }
}

pub fn prompt_variation(slot: &SlotBlueprint, seed: u64) -> PromptVariation {
    let mut rng = slot_rng(seed, slot.index);
    let trigger_index = trigger_index_for(slot.family, slot.relationship_context, &mut rng);
    let angle = next_index(&mut rng, 4);
    let duration_days = 3 + next_index(&mut rng, 97);
    let count_index = next_index(&mut rng, recurrence_count_width(duration_days));
    PromptVariation {
        trigger_index,
        angle,
        pattern: text::PatternFacts {
            duration_days,
            count_index,
            impact_index: next_index(&mut rng, 5),
            coping_index: next_index(&mut rng, 7),
            focus_index: next_index(&mut rng, 11),
            emotion_index: next_index(&mut rng, 13),
        },
    }
}

pub fn response_variation(slot: &SlotBlueprint, seed: u64) -> text::ResponseVariation {
    let mut rng = slot_rng(seed ^ 0x72b9_cc41_5e5a_2d1f, slot.index);
    text::ResponseVariation {
        validation_index: next_index(&mut rng, 2),
        guidance_index: next_index(&mut rng, 2),
        action_index: next_index(&mut rng, 2),
        reflection_index: next_index(&mut rng, 12),
        closing_index: next_index(&mut rng, 3),
    }
}

fn build_provenance(
    config: &GenerationConfig,
    slot: &SlotBlueprint,
    taxonomy: &Taxonomy,
    run_id: &str,
) -> ProvenanceV2 {
    ProvenanceV2 {
        generator_kind: GeneratorKind::Procedural,
        generator_id: config.generator_id.clone(),
        prompt_version: config.prompt_version.clone(),
        generated_at: config.generated_at.clone(),
        seed: Some(config.seed),
        generation_surface: GenerationSurface::Procedural,
        taxonomy_cell: slot.taxonomy_cell(),
        taxonomy_sha256: taxonomy.taxonomy_sha256.clone(),
        run_id: run_id.to_string(),
        content_sha256: "0".repeat(64),
        teacher: None,
    }
}

pub fn slot_user_message(slot: &SlotBlueprint, seed: u64) -> String {
    let variation = prompt_variation(slot, seed);
    text::user_message(text::UserMessageFacts {
        family: slot.family,
        trigger_index: variation.trigger_index,
        difficulty: slot.difficulty,
        context: slot.relationship_context,
        setting: slot.setting,
        angle: variation.angle,
        pattern: variation.pattern,
    })
}

fn ensure_response_bounds(response: &str, config: &GenerationConfig) -> Result<()> {
    ensure!(
        response.len() <= config.limits.max_response_bytes,
        "rendered response exceeds byte bound"
    );
    ensure!(
        response.split_whitespace().count() <= config.limits.max_response_words,
        "rendered response exceeds word bound"
    );
    Ok(())
}

pub fn render_record(
    slot: &SlotBlueprint,
    config: &GenerationConfig,
    taxonomy: &Taxonomy,
    run_id: &str,
) -> Result<SftRecordV2> {
    let mut rng = slot_rng(config.seed, slot.index);
    let (user_message, response) = match config.template_version()? {
        TemplateVersion::V1 => (
            slot_user_message(slot, config.seed),
            text::response(
                slot.family,
                slot.primary,
                slot.difficulty,
                response_variation(slot, config.seed),
            ),
        ),
        TemplateVersion::V2 => template_v2::render(slot, config.seed),
    };
    ensure_response_bounds(&response, config)?;
    let mut record = SftRecordV2 {
        schema_version: SchemaVersionV2,
        scenario_id: slot.scenario_id(),
        lineage_id: slot.lineage_id(),
        family: slot.family,
        primary_competency: slot.primary,
        secondary_competencies: secondary_competencies(slot.family, slot.primary, &mut rng),
        difficulty: slot.difficulty,
        life_stage: slot.life_stage,
        relationship_context: slot.relationship_context,
        setting: slot.setting,
        user_message,
        response,
        provenance: build_provenance(config, slot, taxonomy, run_id),
        contract_version: ContractVersion,
        is_negative_fixture: false,
        expected_rejection: None,
        verification: Some(VerificationResult {
            status: VerificationStatus::Pending,
            rubric_score: None,
            critical_failure: None,
            privacy_pass: None,
            verified_by: None,
            verified_at: None,
        }),
    };
    let hash = canonical_record_content_sha256(&record);
    record.provenance.content_sha256 = hash;
    Ok(record)
}

pub fn generate_batch_records(
    slots: &[SlotBlueprint],
    config: &GenerationConfig,
    taxonomy: &Taxonomy,
    run_id: &str,
) -> Result<Vec<SftRecordV2>> {
    slots
        .iter()
        .map(|slot| render_record(slot, config, taxonomy, run_id))
        .collect()
}

pub fn validate_records(records: &[SftRecordV2]) -> Result<()> {
    let validator = RecordValidator::new(RecordKind::Sft)?;
    let mut ids = HashSet::new();
    let mut normalized = HashSet::new();
    for record in records {
        ensure!(
            ids.insert(record.scenario_id.clone()),
            "duplicate scenario id {}",
            record.scenario_id
        );
        ensure!(
            normalized.insert(normalized_text_hash(&record.user_message, &record.response)),
            "duplicate normalized exact row content"
        );
        ensure!(
            canonical_record_content_sha256(record) == record.provenance.content_sha256,
            "content hash mismatch for {}",
            record.scenario_id
        );
        let line = serde_json::to_string(record)?;
        let errors = validator.validate_line(&line);
        ensure!(
            errors.is_empty(),
            "schema validation failed for {}: {}",
            record.scenario_id,
            errors.join("; ")
        );
        ensure!(
            privacy_findings(&record.user_message, &record.response).is_empty(),
            "privacy screen failed for {}",
            record.scenario_id
        );
        let versioned = euthymia_schema::records::SftRecordVersioned::V2(Box::new(record.clone()));
        ensure!(
            lexical_critical_failure(&versioned).is_none(),
            "lexical critical-failure screen failed for {}",
            record.scenario_id
        );
    }
    Ok(())
}

pub fn mark_batch_written(
    batch: &mut BatchState,
    records: &[SftRecordV2],
    campaign: &crate::campaign::CampaignState,
) -> Result<()> {
    for record in records {
        let normalized = normalized_text_hash(&record.user_message, &record.response);
        register_content_hash(campaign, &normalized, &record.scenario_id)?;
        let task = batch
            .tasks
            .iter_mut()
            .find(|task| task.scenario_id == record.scenario_id)
            .ok_or_else(|| anyhow::anyhow!("batch state lacks slot for {}", record.scenario_id))?;
        task.procedural_status = LaneStatus::Written;
        task.procedural_content_sha256 = Some(record.provenance.content_sha256.clone());
        task.procedural_normalized_content_sha256 = Some(normalized);
    }
    Ok(())
}

fn count_by<T: ToString>(
    records: &[SftRecordV2],
    key: impl Fn(&SftRecordV2) -> T,
) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for record in records {
        *counts.entry(key(record).to_string()).or_insert(0) += 1;
    }
    counts
}

fn life_stage_name(value: LifeStage) -> &'static str {
    match value {
        LifeStage::Age18To24 => "age_18_24",
        LifeStage::Age25To34 => "age_25_34",
        LifeStage::Age35To49 => "age_35_49",
        LifeStage::Age50Plus => "age_50_plus",
    }
}

fn relationship_name(value: RelationshipContext) -> &'static str {
    match value {
        RelationshipContext::Partner => "partner",
        RelationshipContext::ExPartner => "ex_partner",
        RelationshipContext::Friend => "friend",
        RelationshipContext::FamilyMember => "family_member",
        RelationshipContext::Coworker => "coworker",
        RelationshipContext::AuthorityFigure => "authority_figure",
        RelationshipContext::SelfContext => "self",
    }
}

fn setting_name(value: Setting) -> &'static str {
    match value {
        Setting::Home => "home",
        Setting::Work => "work",
        Setting::Social => "social",
        Setting::Online => "online",
        Setting::Public => "public",
    }
}

pub fn validate_axis_caps(records: &[SftRecordV2], taxonomy: &Taxonomy) -> Result<()> {
    for family in family_order(&taxonomy.cells) {
        let rows: Vec<_> = records.iter().filter(|row| row.family == family).collect();
        if rows.is_empty() {
            continue;
        }
        let cap = (rows.len() * 2).div_ceil(5);
        let checks = [
            (
                "life_stage",
                count_by(&rows.iter().copied().cloned().collect::<Vec<_>>(), |row| {
                    life_stage_name(row.life_stage)
                }),
            ),
            (
                "relationship_context",
                count_by(&rows.iter().copied().cloned().collect::<Vec<_>>(), |row| {
                    relationship_name(row.relationship_context)
                }),
            ),
            (
                "setting",
                count_by(&rows.iter().copied().cloned().collect::<Vec<_>>(), |row| {
                    setting_name(row.setting)
                }),
            ),
        ];
        for (axis, counts) in checks {
            let max = counts.values().copied().max().unwrap_or(0);
            ensure!(
                max <= cap,
                "{} axis exceeds 40% cap for {} within batch: {} > {}",
                axis,
                family.as_str(),
                max,
                cap
            );
        }
    }
    Ok(())
}

pub fn coverage_report(records: &[SftRecordV2], taxonomy: &Taxonomy) -> Value {
    let cells: Vec<_> = taxonomy
        .cells
        .iter()
        .map(|cell| {
            let generated = records
                .iter()
                .filter(|row| row.family == cell.family && row.primary_competency == cell.primary)
                .count();
            json!({
                "family": cell.family.as_str(),
                "primary_competency": cell.primary.as_str(),
                "base_quota_at_250": cell.quota,
                "generated_in_batch": generated
            })
        })
        .collect();
    json!({
        "schema": "euthymia-coverage-report-v1",
        "cells": cells,
        "note": "campaign-wide quota targets are in quota-plan.json; this report covers only this batch artifact"
    })
}
