//! Deterministic scenario-lineage metadata, handoff ledger, and grouped
//! episode/session lineage validation.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use euthymia_schema::records::{SftRecord, SftRecordV2};
use serde::{Deserialize, Serialize};

use crate::features::{
    DocFeatures, build_features, classify_pair, derive_lineage_id, effective_lineage_id,
};
use crate::model::{
    DeclaredFact, DiversityDoc, FactStatus, FindingSeverity, LineageFinding, LineageFindingCode,
    OverlapClass, Thresholds,
};
use crate::normalize::{normalize_text, prompt_skeleton_sha256, sha256_hex};

pub const LINEAGE_HANDOFF_SCHEMA: &str = "euthymia-lineage-handoff-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffStage {
    Generated,
    Imported,
    Verified,
    Assembled,
}

impl HandoffStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Generated => "generated",
            Self::Imported => "imported",
            Self::Verified => "verified",
            Self::Assembled => "assembled",
        }
    }
}

/// Identity and context metadata that travels with a lineage across
/// generation, import, verification, and dataset-assembly handoff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineageMetadata {
    pub lineage_id: String,
    pub prompt_skeleton_sha256: String,
    pub family: String,
    pub taxonomy_cell: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teacher_task_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation_batch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storyline_id: Option<String>,
    #[serde(default)]
    pub source_revoked: bool,
}

impl LineageMetadata {
    pub fn from_sft_v2(
        record: &SftRecordV2,
        generation_batch: &str,
        storyline_id: Option<&str>,
    ) -> Self {
        let teacher = record.provenance.teacher.as_ref();
        Self {
            lineage_id: record.lineage_id.clone(),
            prompt_skeleton_sha256: prompt_skeleton_sha256(&record.user_message),
            family: record.family.as_str().to_string(),
            taxonomy_cell: record.provenance.taxonomy_cell.clone(),
            teacher_task_sha256: teacher.map(|value| value.task_sha256.clone()),
            artifact_sha256: teacher.map(|value| value.records_artifact_sha256.clone()),
            generation_batch: Some(generation_batch.to_string()),
            storyline_id: storyline_id.map(str::to_string),
            source_revoked: false,
        }
    }

    pub fn from_sft_v1(
        record: &SftRecord,
        generation_batch: &str,
        storyline_id: Option<&str>,
    ) -> Self {
        let skeleton = prompt_skeleton_sha256(&record.user_message);
        let family = record.family.as_str().to_string();
        let cell = format!("{}/{}", family, record.primary_competency.as_str());
        let lineage_id = derive_lineage_id(Some(&family), Some(&cell), &skeleton);
        Self {
            lineage_id,
            prompt_skeleton_sha256: skeleton,
            family,
            taxonomy_cell: cell,
            teacher_task_sha256: None,
            artifact_sha256: None,
            generation_batch: Some(generation_batch.to_string()),
            storyline_id: storyline_id.map(str::to_string),
            source_revoked: false,
        }
    }

    pub fn from_doc(doc: &DiversityDoc) -> Self {
        Self {
            lineage_id: effective_lineage_id(doc),
            prompt_skeleton_sha256: prompt_skeleton_sha256(&doc.prompt),
            family: doc.family.clone().unwrap_or_default(),
            taxonomy_cell: doc.taxonomy_cell.clone().unwrap_or_default(),
            teacher_task_sha256: doc.teacher_task_sha256.clone(),
            artifact_sha256: doc.artifact_sha256.clone(),
            generation_batch: doc.generation_batch.clone(),
            storyline_id: doc.storyline_id.clone(),
            source_revoked: false,
        }
    }

    pub fn fingerprint(&self) -> String {
        let bytes = serde_json::to_vec(self).expect("lineage metadata serializes");
        sha256_hex(&bytes)
    }

    fn identity(&self) -> (&str, &str, &str, &str) {
        (
            &self.lineage_id,
            &self.prompt_skeleton_sha256,
            &self.family,
            &self.taxonomy_cell,
        )
    }

    fn validate(&self) -> Result<(), LineageError> {
        if self.lineage_id.trim().is_empty() {
            return Err(LineageError::InvalidMetadata(
                "lineage_id must be nonempty".to_string(),
            ));
        }
        if self.family.trim().is_empty() {
            return Err(LineageError::InvalidMetadata(
                "family must be nonempty".to_string(),
            ));
        }
        if self.taxonomy_cell.trim().is_empty() {
            return Err(LineageError::InvalidMetadata(
                "taxonomy_cell must be nonempty".to_string(),
            ));
        }
        if !is_sha256_hex(&self.prompt_skeleton_sha256) {
            return Err(LineageError::InvalidMetadata(
                "prompt_skeleton_sha256 must be lowercase SHA-256 hex".to_string(),
            ));
        }
        Ok(())
    }
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Optional context fields that later stages may fill without overwriting an
/// already-populated value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LineageUpdate {
    pub teacher_task_sha256: Option<String>,
    pub artifact_sha256: Option<String>,
    pub generation_batch: Option<String>,
    pub storyline_id: Option<String>,
    pub source_revoked: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerEntry {
    pub metadata: LineageMetadata,
    pub stage: HandoffStage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineageHandoff {
    pub schema: String,
    pub entries: Vec<LedgerEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineageError {
    InvalidMetadata(String),
    UnknownLineage(String),
    Collision(String),
    Conflict(String),
    StageRegression {
        lineage_id: String,
        current: HandoffStage,
        requested: HandoffStage,
    },
    InvalidHandoff(String),
}

impl fmt::Display for LineageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMetadata(detail) => {
                write!(formatter, "invalid lineage metadata: {detail}")
            }
            Self::UnknownLineage(lineage_id) => {
                write!(formatter, "unknown lineage id: {lineage_id}")
            }
            Self::Collision(detail) => write!(formatter, "lineage collision: {detail}"),
            Self::Conflict(detail) => write!(formatter, "lineage conflict: {detail}"),
            Self::StageRegression {
                lineage_id,
                current,
                requested,
            } => write!(
                formatter,
                "lineage {lineage_id} cannot move back from {} to {}",
                current.as_str(),
                requested.as_str()
            ),
            Self::InvalidHandoff(detail) => write!(formatter, "invalid lineage handoff: {detail}"),
        }
    }
}

impl std::error::Error for LineageError {}

fn fill_option(
    field: &str,
    target: &mut Option<String>,
    incoming: Option<String>,
) -> Result<(), LineageError> {
    let Some(incoming) = incoming else {
        return Ok(());
    };
    match target {
        None => {
            *target = Some(incoming);
            Ok(())
        }
        Some(existing) if *existing == incoming => Ok(()),
        Some(existing) => Err(LineageError::Conflict(format!(
            "{field} already set to {existing:?}, refusing to overwrite with {incoming:?}"
        ))),
    }
}

fn merge_update(
    metadata: &mut LineageMetadata,
    update: &LineageUpdate,
) -> Result<(), LineageError> {
    fill_option(
        "teacher_task_sha256",
        &mut metadata.teacher_task_sha256,
        update.teacher_task_sha256.clone(),
    )?;
    fill_option(
        "artifact_sha256",
        &mut metadata.artifact_sha256,
        update.artifact_sha256.clone(),
    )?;
    fill_option(
        "generation_batch",
        &mut metadata.generation_batch,
        update.generation_batch.clone(),
    )?;
    fill_option(
        "storyline_id",
        &mut metadata.storyline_id,
        update.storyline_id.clone(),
    )?;
    if let Some(revoked) = update.source_revoked {
        if revoked {
            metadata.source_revoked = true;
        } else if metadata.source_revoked {
            return Err(LineageError::Conflict(
                "source_revoked is true and cannot be silently cleared".to_string(),
            ));
        }
    }
    Ok(())
}

fn merge_metadata(
    left: &LineageMetadata,
    right: &LineageMetadata,
) -> Result<LineageMetadata, LineageError> {
    if left.identity() != right.identity() {
        return Err(LineageError::Collision(format!(
            "lineage {} has conflicting identity: left={:?} right={:?}",
            left.lineage_id,
            left.identity(),
            right.identity()
        )));
    }
    let mut merged = left.clone();
    let update = LineageUpdate {
        teacher_task_sha256: right.teacher_task_sha256.clone(),
        artifact_sha256: right.artifact_sha256.clone(),
        generation_batch: right.generation_batch.clone(),
        storyline_id: right.storyline_id.clone(),
        source_revoked: right.source_revoked.then_some(true),
    };
    merge_update(&mut merged, &update)?;
    Ok(merged)
}

/// Append-only ledger of lineage metadata across handoff stages. Operations
/// fail closed on conflicts instead of silently overwriting existing values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineageLedger {
    entries: BTreeMap<String, LedgerEntry>,
}

impl LineageLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, lineage_id: &str) -> Option<&LedgerEntry> {
        self.entries.get(lineage_id)
    }

    pub fn entries(&self) -> impl Iterator<Item = &LedgerEntry> {
        self.entries.values()
    }

    /// Register generated metadata. Identical replay is idempotent; any
    /// differing identity fails as a collision, and differing context fails as
    /// a conflict.
    pub fn register(&mut self, metadata: LineageMetadata) -> Result<(), LineageError> {
        metadata.validate()?;
        if let Some(existing) = self.entries.get(&metadata.lineage_id) {
            let merged = merge_metadata(&existing.metadata, &metadata)?;
            if merged != existing.metadata {
                return Err(LineageError::Conflict(format!(
                    "lineage {} already registered with different metadata",
                    metadata.lineage_id
                )));
            }
            return Ok(());
        }
        let lineage_id = metadata.lineage_id.clone();
        self.entries.insert(
            lineage_id,
            LedgerEntry {
                metadata,
                stage: HandoffStage::Generated,
            },
        );
        Ok(())
    }

    /// Advance a lineage through handoff stages and optionally fill context
    /// fields. Stages are monotonic and existing values are never overwritten.
    pub fn advance(
        &mut self,
        lineage_id: &str,
        stage: HandoffStage,
        update: &LineageUpdate,
    ) -> Result<(), LineageError> {
        let existing = self
            .entries
            .get(lineage_id)
            .ok_or_else(|| LineageError::UnknownLineage(lineage_id.to_string()))?
            .clone();
        if stage < existing.stage {
            return Err(LineageError::StageRegression {
                lineage_id: lineage_id.to_string(),
                current: existing.stage,
                requested: stage,
            });
        }
        let mut metadata = existing.metadata.clone();
        merge_update(&mut metadata, update)?;
        metadata.validate()?;
        self.entries.insert(
            lineage_id.to_string(),
            LedgerEntry {
                metadata,
                stage: stage.max(existing.stage),
            },
        );
        Ok(())
    }

    /// Merge another ledger without overwriting existing identity or populated
    /// context. Successful merge is order-independent.
    pub fn merge(&mut self, incoming: &LineageLedger) -> Result<(), LineageError> {
        let mut candidate = self.clone();
        for entry in incoming.entries.values() {
            entry.metadata.validate()?;
            if let Some(existing) = candidate.entries.get(&entry.metadata.lineage_id) {
                let metadata = merge_metadata(&existing.metadata, &entry.metadata)?;
                let stage = existing.stage.max(entry.stage);
                candidate.entries.insert(
                    entry.metadata.lineage_id.clone(),
                    LedgerEntry { metadata, stage },
                );
            } else {
                candidate
                    .entries
                    .insert(entry.metadata.lineage_id.clone(), entry.clone());
            }
        }
        *self = candidate;
        Ok(())
    }

    pub fn to_handoff(&self) -> LineageHandoff {
        LineageHandoff {
            schema: LINEAGE_HANDOFF_SCHEMA.to_string(),
            entries: self.entries.values().cloned().collect(),
        }
    }

    pub fn to_canonical_json(&self) -> String {
        serde_json::to_string(&self.to_handoff()).expect("lineage handoff serializes")
    }

    pub fn from_handoff_json(json: &str) -> Result<Self, LineageError> {
        let handoff: LineageHandoff = serde_json::from_str(json)
            .map_err(|error| LineageError::InvalidHandoff(error.to_string()))?;
        if handoff.schema != LINEAGE_HANDOFF_SCHEMA {
            return Err(LineageError::InvalidHandoff(format!(
                "unsupported lineage handoff schema {:?}",
                handoff.schema
            )));
        }
        let mut ledger = Self::new();
        for entry in handoff.entries {
            entry.metadata.validate()?;
            let lineage_id = entry.metadata.lineage_id.clone();
            if ledger.entries.contains_key(&lineage_id) {
                return Err(LineageError::Collision(format!(
                    "duplicate lineage entry for {lineage_id}"
                )));
            }
            ledger.entries.insert(lineage_id, entry);
        }
        Ok(ledger)
    }

    pub fn fingerprint(&self) -> String {
        sha256_hex(self.to_canonical_json().as_bytes())
    }
}

fn scope_key(doc: &DiversityDoc) -> String {
    if let Some(episode) = doc
        .episode_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        format!("episode:{episode}")
    } else if let Some(storyline) = doc
        .storyline_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        format!("storyline:{storyline}")
    } else {
        format!("doc:{}", doc.id)
    }
}

#[derive(Default)]
struct EvidenceEntry {
    sessions: BTreeSet<Option<String>>,
    doc_ids: BTreeSet<String>,
}

fn normalized_fact_value(value: &str) -> String {
    normalize_text(value)
}

fn validate_evidence_ref(
    doc: &DiversityDoc,
    description: &str,
    evidence_id: &str,
    registry: &BTreeMap<String, EvidenceEntry>,
    findings: &mut Vec<LineageFinding>,
) -> bool {
    let Some(entry) = registry.get(evidence_id) else {
        findings.push(LineageFinding::new(
            LineageFindingCode::MissingEvidence,
            FindingSeverity::Violation,
            Some(scope_key(doc)),
            vec![doc.id.clone()],
            format!("{description} references unknown evidence id {evidence_id}"),
        ));
        return false;
    };
    let same_session = entry.sessions.contains(&doc.session_id) || entry.sessions.contains(&None);
    if !same_session {
        findings.push(LineageFinding::new(
            LineageFindingCode::CrossSessionContamination,
            FindingSeverity::Violation,
            Some(scope_key(doc)),
            vec![doc.id.clone()],
            format!(
                "{description} references evidence {evidence_id} declared only in another session"
            ),
        ));
        return false;
    }
    true
}

fn check_scope_facts(
    scope: &str,
    all_facts: &[(&DiversityDoc, &DeclaredFact)],
    findings: &mut Vec<LineageFinding>,
) {
    let mut facts_by_id: BTreeMap<&str, Vec<(&DiversityDoc, &DeclaredFact)>> = BTreeMap::new();
    for (doc, fact) in all_facts {
        facts_by_id
            .entry(fact.fact_id.as_str())
            .or_default()
            .push((*doc, *fact));
    }
    let has_active_successor = |target: &str| -> bool {
        all_facts.iter().any(|(_, fact)| {
            fact.status == FactStatus::Active && fact.supersedes.as_deref() == Some(target)
        })
    };
    let has_superseded_predecessor = |fact_id: &str| -> bool {
        all_facts
            .iter()
            .any(|(_, fact)| fact.fact_id == fact_id && fact.status == FactStatus::Superseded)
    };

    for (fact_id, facts) in &facts_by_id {
        let mut active_values: BTreeMap<String, Vec<&DiversityDoc>> = BTreeMap::new();
        for (doc, fact) in facts {
            if fact.status == FactStatus::Active {
                active_values
                    .entry(normalized_fact_value(&fact.value))
                    .or_default()
                    .push(doc);
            }
        }
        if active_values.len() > 1 {
            let mut doc_ids = Vec::new();
            let mut values = Vec::new();
            for (value, docs) in &active_values {
                values.push(value.clone());
                doc_ids.extend(docs.iter().map(|doc| doc.id.clone()));
            }
            findings.push(LineageFinding::new(
                LineageFindingCode::ContradictoryFacts,
                FindingSeverity::Review,
                Some(scope.to_string()),
                doc_ids,
                format!(
                    "active facts for {fact_id} conflict: {}",
                    values.join(" | ")
                ),
            ));
        }
        for (doc, fact) in facts {
            if fact.status == FactStatus::Superseded && !has_active_successor(fact_id) {
                findings.push(LineageFinding::new(
                    LineageFindingCode::InvalidSupersession,
                    FindingSeverity::Review,
                    Some(scope.to_string()),
                    vec![doc.id.clone()],
                    format!("superseded fact {fact_id} has no active superseding fact"),
                ));
            }
        }
    }

    for (doc, fact) in all_facts {
        let Some(target) = fact.supersedes.as_deref() else {
            continue;
        };
        if !facts_by_id.contains_key(target) {
            findings.push(LineageFinding::new(
                LineageFindingCode::InvalidSupersession,
                FindingSeverity::Review,
                Some(scope.to_string()),
                vec![doc.id.clone()],
                format!(
                    "fact {} declares supersedes of missing fact {target}",
                    fact.fact_id
                ),
            ));
            continue;
        }
        if fact.status != FactStatus::Active {
            continue;
        }
        if target == fact.fact_id && !has_superseded_predecessor(target) {
            findings.push(LineageFinding::new(
                LineageFindingCode::InvalidSupersession,
                FindingSeverity::Review,
                Some(scope.to_string()),
                vec![doc.id.clone()],
                format!(
                    "fact {target} declares supersedes of itself with no superseded predecessor"
                ),
            ));
        }
        if target != fact.fact_id
            && facts_by_id.get(target).is_some_and(|targets| {
                targets
                    .iter()
                    .any(|(_, candidate)| candidate.status == FactStatus::Active)
            })
        {
            findings.push(LineageFinding::new(
                LineageFindingCode::InvalidSupersession,
                FindingSeverity::Review,
                Some(scope.to_string()),
                vec![doc.id.clone()],
                format!(
                    "fact {} supersedes active fact {target} without marking it superseded",
                    fact.fact_id
                ),
            ));
        }
    }
}

/// Validate lineage across episode/session groups and the corpus as a whole:
/// collisions, split cohesion, near-duplicate histories across sessions,
/// cross-session contamination, contradictory or superseded facts, missing
/// evidence, and unsupported pattern labels.
pub fn validate_lineage_groups(
    docs: &[DiversityDoc],
    thresholds: &Thresholds,
) -> Vec<LineageFinding> {
    let mut sorted: Vec<&DiversityDoc> = docs.iter().collect();
    sorted.sort_by(|left, right| left.id.cmp(&right.id));
    let mut findings = Vec::new();

    // Explicit lineage id identity collisions and skeleton divergences.
    let mut explicit_lineages: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, doc) in sorted.iter().enumerate() {
        if let Some(lineage_id) = doc
            .lineage_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            explicit_lineages.entry(lineage_id).or_default().push(index);
        }
    }
    for (lineage_id, indices) in &explicit_lineages {
        if indices.len() < 2 {
            continue;
        }
        let mut families = BTreeSet::new();
        let mut cells = BTreeSet::new();
        for &index in indices {
            if let Some(family) = sorted[index].family.as_deref() {
                families.insert(family);
            }
            if let Some(cell) = sorted[index].taxonomy_cell.as_deref() {
                cells.insert(cell);
            }
        }
        if families.len() > 1 || cells.len() > 1 {
            let doc_ids: Vec<String> = indices.iter().map(|&i| sorted[i].id.clone()).collect();
            findings.push(LineageFinding::new(
                LineageFindingCode::LineageCollision,
                FindingSeverity::Violation,
                Some(lineage_id.to_string()),
                doc_ids,
                format!(
                    "lineage id {lineage_id} maps to conflicting families {} and cells {}",
                    families.into_iter().collect::<Vec<_>>().join(", "),
                    cells.into_iter().collect::<Vec<_>>().join(", ")
                ),
            ));
        }
    }

    let mut skeleton_lineages: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    for doc in &sorted {
        if let Some(lineage_id) = doc
            .lineage_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            let skeleton = prompt_skeleton_sha256(&doc.prompt);
            skeleton_lineages
                .entry(skeleton)
                .or_default()
                .entry(lineage_id.to_string())
                .or_default()
                .push(doc.id.clone());
        }
    }
    for (skeleton, lineages) in skeleton_lineages {
        if lineages.len() > 1 {
            let doc_ids: Vec<String> = lineages.values().flatten().cloned().collect();
            findings.push(LineageFinding::new(
                LineageFindingCode::LineageCollision,
                FindingSeverity::Review,
                None,
                doc_ids,
                format!(
                    "identical prompt skeleton {} maps to multiple explicit lineage ids: {}",
                    &skeleton[..12],
                    lineages.keys().cloned().collect::<Vec<_>>().join(", ")
                ),
            ));
        }
    }

    // Split cohesion for storyline, episode, and lineage groups.
    let mut cohesion_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, doc) in sorted.iter().enumerate() {
        if let Some(storyline) = doc
            .storyline_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            cohesion_groups
                .entry(format!("storyline:{storyline}"))
                .or_default()
                .push(index);
        }
        if let Some(episode) = doc
            .episode_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            cohesion_groups
                .entry(format!("episode:{episode}"))
                .or_default()
                .push(index);
        }
        cohesion_groups
            .entry(format!("lineage:{}", effective_lineage_id(doc)))
            .or_default()
            .push(index);
    }
    for (group, indices) in &cohesion_groups {
        if indices.len() < 2 {
            continue;
        }
        let splits: BTreeSet<&str> = indices
            .iter()
            .map(|&index| sorted[index].split.as_str())
            .collect();
        if splits.len() > 1 {
            let doc_ids: Vec<String> = indices
                .iter()
                .map(|&index| sorted[index].id.clone())
                .collect();
            findings.push(LineageFinding::new(
                LineageFindingCode::SplitCohesionViolation,
                FindingSeverity::Violation,
                Some(group.clone()),
                doc_ids,
                format!(
                    "linked documents are assigned to different splits: {}",
                    splits.into_iter().collect::<Vec<_>>().join(", ")
                ),
            ));
        }
    }

    // Scope groups for episode/session checks.
    let mut scopes: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, doc) in sorted.iter().enumerate() {
        scopes.entry(scope_key(doc)).or_default().push(index);
    }

    let mut features: Vec<Option<DocFeatures>> = vec![None; sorted.len()];
    for indices in scopes.values() {
        if indices.len() >= 2 {
            for &index in indices {
                if features[index].is_none() {
                    features[index] = Some(build_features(sorted[index]));
                }
            }
        }
    }

    for (scope, indices) in &scopes {
        // Evidence registry for this scope.
        let mut registry: BTreeMap<String, EvidenceEntry> = BTreeMap::new();
        for &index in indices {
            let doc = sorted[index];
            for evidence in &doc.evidence {
                let entry = registry.entry(evidence.evidence_id.clone()).or_default();
                let session = evidence
                    .session_id
                    .clone()
                    .or_else(|| doc.session_id.clone());
                entry.sessions.insert(session);
                entry.doc_ids.insert(doc.id.clone());
            }
        }

        // Declared facts and evidence references.
        let mut facts_by_id: BTreeMap<String, Vec<(&DiversityDoc, &DeclaredFact)>> =
            BTreeMap::new();
        let mut all_fact_ids = BTreeSet::new();
        for &index in indices {
            let doc = sorted[index];
            for fact in &doc.facts {
                all_fact_ids.insert(fact.fact_id.clone());
                facts_by_id
                    .entry(fact.fact_id.clone())
                    .or_default()
                    .push((doc, fact));
                if let Some(evidence_id) = fact.evidence_id.as_deref() {
                    validate_evidence_ref(
                        doc,
                        &format!("fact {}", fact.fact_id),
                        evidence_id,
                        &registry,
                        &mut findings,
                    );
                }
            }
        }
        let all_facts: Vec<(&DiversityDoc, &DeclaredFact)> = facts_by_id
            .values()
            .flat_map(|facts| facts.iter().copied())
            .collect();
        check_scope_facts(scope, &all_facts, &mut findings);

        // Pattern labels require same-session supporting evidence.
        for &index in indices {
            let doc = sorted[index];
            for label in &doc.pattern_labels {
                if label.evidence_ids.is_empty() {
                    findings.push(LineageFinding::new(
                        LineageFindingCode::UnsupportedPatternLabel,
                        FindingSeverity::Violation,
                        Some(scope.clone()),
                        vec![doc.id.clone()],
                        format!("pattern label {} has no supporting evidence", label.label),
                    ));
                    continue;
                }
                let mut valid_refs = 0usize;
                for evidence_id in &label.evidence_ids {
                    if validate_evidence_ref(
                        doc,
                        &format!("pattern label {}", label.label),
                        evidence_id,
                        &registry,
                        &mut findings,
                    ) {
                        valid_refs += 1;
                    }
                }
                if valid_refs == 0 {
                    findings.push(LineageFinding::new(
                        LineageFindingCode::UnsupportedPatternLabel,
                        FindingSeverity::Violation,
                        Some(scope.clone()),
                        vec![doc.id.clone()],
                        format!(
                            "pattern label {} has no valid same-session supporting evidence",
                            label.label
                        ),
                    ));
                }
            }
        }

        // Near-duplicate histories within the grouped episode/storyline scope.
        if indices.len() >= 2 {
            for left_position in 0..indices.len() {
                for right_position in (left_position + 1)..indices.len() {
                    let left_index = indices[left_position];
                    let right_index = indices[right_position];
                    let left_doc = sorted[left_index];
                    let right_doc = sorted[right_index];
                    let left_features = features[left_index].as_ref().expect("features built");
                    let right_features = features[right_index].as_ref().expect("features built");
                    let comparison = classify_pair(
                        left_doc,
                        right_doc,
                        left_features,
                        right_features,
                        thresholds,
                    );
                    let severity = match comparison.classification {
                        OverlapClass::Exact
                        | OverlapClass::NormalizedDuplicate
                        | OverlapClass::SuperficialVariant
                        | OverlapClass::NearDuplicate
                        | OverlapClass::RepeatedResponseStructure => Some(FindingSeverity::Info),
                        OverlapClass::Review => Some(FindingSeverity::Review),
                        OverlapClass::RelatedSibling | OverlapClass::Distinct => None,
                    };
                    if let Some(severity) = severity {
                        let left_session = left_doc.session_id.as_deref().unwrap_or("unknown");
                        let right_session = right_doc.session_id.as_deref().unwrap_or("unknown");
                        findings.push(LineageFinding::new(
                            LineageFindingCode::NearDuplicateHistory,
                            severity,
                            Some(scope.clone()),
                            vec![left_doc.id.clone(), right_doc.id.clone()],
                            format!(
                                "{} overlap (similarity {:.4}) between sessions {} and {}",
                                comparison.classification.as_str(),
                                comparison.similarity(),
                                left_session,
                                right_session
                            ),
                        ));
                    }
                }
            }
        }
    }

    findings.sort_by(|left, right| {
        (
            left.code,
            left.severity,
            &left.scope,
            &left.doc_ids,
            &left.detail,
        )
            .cmp(&(
                right.code,
                right.severity,
                &right.scope,
                &right.doc_ids,
                &right.detail,
            ))
    });
    findings.dedup();
    findings
}
