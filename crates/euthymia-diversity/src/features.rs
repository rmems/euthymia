//! Per-document features, view similarity metrics, and pair classification.

use std::collections::BTreeSet;

use crate::model::{DialogueTurn, DiversityDoc, OverlapClass, SlotKind, Thresholds};
use crate::normalize::{
    content_token_hashes, normalized_tokens, prompt_skeleton, prompt_skeleton_sha256,
    response_template_signature, sha256_bytes, sha256_hex, shingle_hashes,
};

#[derive(Debug, Clone)]
pub(crate) struct ViewFeatures {
    pub has_text: bool,
    pub exact_sha256: [u8; 32],
    pub normalized_sha256: [u8; 32],
    pub skeleton_sha256: [u8; 32],
    pub content: Vec<u64>,
    pub shingles: Vec<u64>,
    pub slots: BTreeSet<SlotKind>,
}

impl ViewFeatures {
    pub fn build(text: &str) -> Self {
        let has_text = !text.trim().is_empty();
        let tokens = normalized_tokens(text);
        let normalized = tokens.join(" ");
        let skeleton = prompt_skeleton(text);
        let skeleton_string = skeleton.as_string();
        Self {
            has_text,
            exact_sha256: sha256_bytes(text.as_bytes()),
            normalized_sha256: sha256_bytes(normalized.as_bytes()),
            skeleton_sha256: sha256_bytes(skeleton_string.as_bytes()),
            content: content_token_hashes(&tokens),
            shingles: shingle_hashes(&tokens),
            slots: skeleton.slots,
        }
    }

    fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.content.capacity() * std::mem::size_of::<u64>()
            + self.shingles.capacity() * std::mem::size_of::<u64>()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DocFeatures {
    pub full: ViewFeatures,
    pub prompt: ViewFeatures,
    pub response: ViewFeatures,
    pub rejected: Option<ViewFeatures>,
    pub dialogue: Option<ViewFeatures>,
    pub facts: Option<ViewFeatures>,
    pub coping: Option<ViewFeatures>,
    pub emotions: Option<ViewFeatures>,
    pub response_template_signature: String,
    pub slots: BTreeSet<SlotKind>,
}

fn optional_view(text: String) -> Option<ViewFeatures> {
    (!text.trim().is_empty()).then(|| ViewFeatures::build(&text))
}

fn dialogue_text(dialogue: &[DialogueTurn]) -> String {
    dialogue
        .iter()
        .map(|turn| turn.text.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn full_text(doc: &DiversityDoc) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !doc.dialogue.is_empty() {
        for turn in &doc.dialogue {
            if !turn.text.is_empty() {
                parts.push(&turn.text);
            }
        }
    } else {
        if !doc.prompt.is_empty() {
            parts.push(&doc.prompt);
        }
        if !doc.response.is_empty() {
            parts.push(&doc.response);
        }
    }
    if let Some(rejected) = doc.rejected_response.as_deref()
        && !rejected.is_empty()
    {
        parts.push(rejected);
    }
    parts.join("\n")
}

pub(crate) fn build_features(doc: &DiversityDoc) -> DocFeatures {
    let prompt = ViewFeatures::build(&doc.prompt);
    let response = ViewFeatures::build(&doc.response);
    let full = ViewFeatures::build(&full_text(doc));
    let rejected = doc
        .rejected_response
        .as_deref()
        .and_then(|value| optional_view(value.to_string()));
    let dialogue = (!doc.dialogue.is_empty())
        .then(|| optional_view(dialogue_text(&doc.dialogue)))
        .flatten();
    let facts = optional_view(doc.scenario_facts.join("\n"));
    let coping = optional_view(doc.coping_actions.join("\n"));
    let emotions = optional_view(doc.emotional_reactions.join("\n"));
    let mut slots = prompt.slots.clone();
    slots.extend(response.slots.iter().copied());
    DocFeatures {
        full,
        prompt,
        response,
        rejected,
        dialogue,
        facts,
        coping,
        emotions,
        response_template_signature: response_template_signature(&doc.response),
        slots,
    }
}

impl DocFeatures {
    pub fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.full.approx_bytes()
            + self.prompt.approx_bytes()
            + self.response.approx_bytes()
            + self.rejected.as_ref().map_or(0, |view| view.approx_bytes())
            + self.dialogue.as_ref().map_or(0, |view| view.approx_bytes())
            + self.facts.as_ref().map_or(0, |view| view.approx_bytes())
            + self.coping.as_ref().map_or(0, |view| view.approx_bytes())
            + self.emotions.as_ref().map_or(0, |view| view.approx_bytes())
            + self.response_template_signature.capacity()
    }
}

/// Deterministic lineage id derived from family, taxonomy cell, and prompt
/// skeleton when a row does not carry an explicit lineage id.
pub fn derive_lineage_id(
    family: Option<&str>,
    taxonomy_cell: Option<&str>,
    skeleton_sha256: &str,
) -> String {
    let input = format!(
        "{}|{}|{}",
        family.unwrap_or(""),
        taxonomy_cell.unwrap_or(""),
        skeleton_sha256
    );
    format!("lin-{}", &sha256_hex(input.as_bytes())[..16])
}

pub fn effective_lineage_id(doc: &DiversityDoc) -> String {
    if let Some(id) = &doc.lineage_id
        && !id.trim().is_empty()
    {
        return id.clone();
    }
    derive_lineage_id(
        doc.family.as_deref(),
        doc.taxonomy_cell.as_deref(),
        &prompt_skeleton_sha256(&doc.prompt),
    )
}

fn jaccard(left: &[u64], right: &[u64]) -> f64 {
    if left.is_empty() && right.is_empty() {
        return 0.0;
    }
    let mut intersection = 0usize;
    let mut i = 0usize;
    let mut j = 0usize;
    while i < left.len() && j < right.len() {
        match left[i].cmp(&right[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                intersection += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let union = left.len() + right.len() - intersection;
    if union == 0 {
        0.0
    } else {
        intersection as f64 / union as f64
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ViewPair {
    pub present: bool,
    pub exact: bool,
    pub normalized_equal: bool,
    pub skeleton_equal: bool,
    pub content_jaccard: f64,
    pub shingle_jaccard: f64,
    pub similarity: f64,
}

pub(crate) fn view_pair(left: &ViewFeatures, right: &ViewFeatures) -> ViewPair {
    if !left.has_text || !right.has_text {
        return ViewPair::default();
    }
    let content_jaccard = jaccard(&left.content, &right.content);
    let shingle_jaccard = jaccard(&left.shingles, &right.shingles);
    let similarity = if left.shingles.is_empty() || right.shingles.is_empty() {
        content_jaccard
    } else {
        (content_jaccard + shingle_jaccard) / 2.0
    };
    ViewPair {
        present: true,
        exact: left.exact_sha256 == right.exact_sha256,
        normalized_equal: left.normalized_sha256 == right.normalized_sha256,
        skeleton_equal: left.skeleton_sha256 == right.skeleton_sha256,
        content_jaccard,
        shingle_jaccard,
        similarity,
    }
}

fn optional_pair(left: &Option<ViewFeatures>, right: &Option<ViewFeatures>) -> ViewPair {
    match (left, right) {
        (Some(left), Some(right)) => view_pair(left, right),
        _ => ViewPair::default(),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PairComparison {
    pub classification: OverlapClass,
    pub full: ViewPair,
    pub prompt: ViewPair,
    pub response: ViewPair,
    pub rejected: ViewPair,
    pub dialogue: ViewPair,
    pub facts: ViewPair,
    pub coping: ViewPair,
    pub emotions: ViewPair,
    pub response_structure_shared: bool,
    pub slots: Vec<SlotKind>,
    pub shared_group: Option<String>,
}

impl PairComparison {
    pub fn similarity(&self) -> f64 {
        self.full.similarity
    }
}

pub(crate) fn classify_pair(
    left_doc: &DiversityDoc,
    right_doc: &DiversityDoc,
    left: &DocFeatures,
    right: &DocFeatures,
    thresholds: &Thresholds,
) -> PairComparison {
    let full = view_pair(&left.full, &right.full);
    let prompt = view_pair(&left.prompt, &right.prompt);
    let response = view_pair(&left.response, &right.response);
    let rejected = optional_pair(&left.rejected, &right.rejected);
    let dialogue = optional_pair(&left.dialogue, &right.dialogue);
    let facts = optional_pair(&left.facts, &right.facts);
    let coping = optional_pair(&left.coping, &right.coping);
    let emotions = optional_pair(&left.emotions, &right.emotions);

    let prompt_skeleton_equal = prompt.present && prompt.skeleton_equal;
    let response_skeleton_equal = response.present && response.skeleton_equal;
    let response_structure_shared = response.present
        && !left.response_template_signature.is_empty()
        && (response_skeleton_equal
            || left.response_template_signature == right.response_template_signature);

    let same_storyline = match (&left_doc.storyline_id, &right_doc.storyline_id) {
        (Some(left_id), Some(right_id)) => !left_id.trim().is_empty() && left_id == right_id,
        _ => false,
    };
    let left_lineage = effective_lineage_id(left_doc);
    let right_lineage = effective_lineage_id(right_doc);
    let same_lineage = !left_lineage.trim().is_empty() && left_lineage == right_lineage;
    let sibling = same_storyline || same_lineage;
    let shared_group = if same_storyline {
        left_doc.storyline_id.clone()
    } else if same_lineage {
        Some(left_lineage)
    } else {
        None
    };

    let exact = full.present && full.exact;
    let normalized = full.present && !exact && full.normalized_equal;
    let superficial = full.present
        && !exact
        && !normalized
        && (full.skeleton_equal
            || (prompt_skeleton_equal
                && (response_skeleton_equal || response.similarity >= thresholds.review)));

    let classification = if exact {
        OverlapClass::Exact
    } else if normalized {
        OverlapClass::NormalizedDuplicate
    } else if superficial {
        OverlapClass::SuperficialVariant
    } else if sibling {
        OverlapClass::RelatedSibling
    } else if full.present && full.similarity >= thresholds.near_duplicate {
        OverlapClass::NearDuplicate
    } else if response_structure_shared && response.similarity >= thresholds.near_duplicate {
        OverlapClass::RepeatedResponseStructure
    } else if (full.present && full.similarity >= thresholds.review)
        || (response_structure_shared && response.similarity >= thresholds.review)
    {
        OverlapClass::Review
    } else {
        OverlapClass::Distinct
    };

    let mut slots = left.slots.clone();
    slots.extend(right.slots.iter().copied());

    PairComparison {
        classification,
        full,
        prompt,
        response,
        rejected,
        dialogue,
        facts,
        coping,
        emotions,
        response_structure_shared,
        slots: slots.into_iter().collect(),
        shared_group,
    }
}
