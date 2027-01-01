use std::collections::BTreeMap;

use euthymia_schema::records::SftRecordV2;
use serde_json::{Value, json};

use crate::plan::SlotBlueprint;
use crate::procedural::{prompt_variation, response_variation};

pub(crate) fn unique_exact_stats(values: impl Iterator<Item = String>, total: usize) -> Value {
    let mut counts = BTreeMap::<String, usize>::new();
    for value in values {
        *counts.entry(value).or_insert(0) += 1;
    }
    let max_repetition = counts.values().copied().max().unwrap_or(0);
    json!({
        "unique": counts.len(),
        "total": total,
        "unique_ratio": if total == 0 { 1.0 } else { counts.len() as f64 / total as f64 },
        "max_repetition": max_repetition
    })
}

fn long_clauses(text: &str) -> impl Iterator<Item = &str> {
    text.split(['.', ';'])
        .map(str::trim)
        .filter(|phrase| phrase.len() >= 40)
}

pub(crate) fn repeated_phrase_report(records: &[SftRecordV2]) -> Value {
    let mut counts = BTreeMap::<String, usize>::new();
    let mut total = 0usize;
    for record in records {
        for phrase in long_clauses(&record.user_message).chain(long_clauses(&record.response)) {
            total += 1;
            *counts.entry(phrase.to_string()).or_insert(0) += 1;
        }
    }
    let mut repeated: Vec<_> = counts
        .iter()
        .filter(|(_, count)| **count > 1)
        .map(|(phrase, count)| json!({"phrase":phrase,"count":count}))
        .collect();
    repeated.sort_by_key(|item| item["count"].as_u64().unwrap_or(0));
    repeated.reverse();
    repeated.truncate(10);
    json!({
        "total_long_clauses": total,
        "unique_long_clauses": counts.len(),
        "max_repetition": counts.values().copied().max().unwrap_or(0),
        "top_repeated": repeated
    })
}

pub fn diversity_report(records: &[SftRecordV2], slots: &[SlotBlueprint], seed: u64) -> Value {
    let prompt_keys: Vec<String> = slots
        .iter()
        .map(|slot| {
            let variation = prompt_variation(slot, seed);
            format!(
                "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
                slot.family.as_str(),
                variation.trigger_index,
                variation.angle,
                variation.pattern.duration_days,
                variation.pattern.count_index,
                variation.pattern.impact_index,
                variation.pattern.coping_index,
                variation.pattern.focus_index,
                variation.pattern.emotion_index,
                slot.difficulty as usize
            )
        })
        .collect();
    let response_keys: Vec<String> = slots
        .iter()
        .map(|slot| {
            let variation = response_variation(slot, seed);
            format!(
                "{}:{}:{}:{}:{}:{}:{}:{}",
                slot.family.as_str(),
                slot.primary.as_str(),
                variation.validation_index,
                variation.guidance_index,
                variation.action_index,
                variation.reflection_index,
                variation.closing_index,
                slot.difficulty as usize
            )
        })
        .collect();
    let total = records.len();
    json!({
        "schema": "euthymia-procedural-diversity-report-v1",
        "row_count": total,
        "exact_prompts": unique_exact_stats(records.iter().map(|record| record.user_message.clone()), total),
        "exact_responses": unique_exact_stats(records.iter().map(|record| record.response.clone()), total),
        "prompt_template_combinations": unique_exact_stats(prompt_keys.into_iter(), total),
        "response_template_combinations": unique_exact_stats(response_keys.into_iter(), total),
        "repeated_phrases": repeated_phrase_report(records),
        "limitations": "procedural generation combines bounded, curated semantic axes; exact diversity is high at calibration scale, but shared clause inventory remains visible at larger scales and is not a substitute for teacher or human-authored variety"
    })
}
