# Scenario-lineage and semantic-diversity verification

The `euthymia-diversity` crate is an offline, deterministic audit gate for
expanded corpora: SFT single-turn and multi-turn rows, DPO pairs, retrieval,
development material, and held-out or sealed-benchmark references. It reports
duplicates, superficial variants, near-duplicates, repeated response
structures, template collapse, evaluation contamination, and grouped
episode/session lineage problems.

It is advisory verification, not admission. It never deletes, rewrites,
cancels, or admits documents, and it does not change the
`euthymia-admit` admission requirements, rubric, or schema validators. Every
quarantine or review entry is an input to independent human review. No
embedding model, external API, or network call is used.

## Commands

Run from the repository root:

```sh
# Audit a corpus of documents (JSON array or JSONL, one document per line).
cargo run -p euthymia-diversity --bin euthymia-diversity -- audit \
  --input corpus.jsonl \
  --policy policy.json \
  --output target/diversity-audit.json

# Run the checked-in calibration fixture and report false positives and missed overlaps.
cargo run -p euthymia-diversity --bin euthymia-diversity -- calibrate \
  --fixture crates/euthymia-diversity/tests/fixtures/calibration.v1.json

cargo test -p euthymia-diversity
```

The policy JSON is optional; omitted fields use `AuditPolicy::default()`:

```json
{
  "revoked_sources": ["rights-withdrawn-source"],
  "exposed_sources": ["published-development-fixture"],
  "thresholds": {
    "near_duplicate": 0.62,
    "review": 0.42,
    "template_collapse": 0.20
  },
  "max_report_entries": 200,
  "sensitivity_scales": [0.8, 0.9, 1.0, 1.1, 1.25]
}
```

## Document model

A `DiversityDoc` carries `id`, `lane`
(`sft_single_turn`, `sft_multi_turn`, `dpo`, `retrieval`, `development`,
`evaluation`), `split` (`train`, `validation`, `development`, `evaluation`,
`sealed_benchmark`, `retrieval`), `prompt`, `response`, and optional
`rejected_response`, multi-turn `dialogue`, structured views
(`scenario_facts`, `coping_actions`, `emotional_reactions`), lineage metadata
(`lineage_id`, `storyline_id`, `episode_id`, `session_id`, `family`,
`taxonomy_cell`, `generation_batch`, `teacher_task_sha256`,
`artifact_sha256`), `source_ids`, `evidence`, declared `facts`, and
`pattern_labels`.

Documents are sorted by `id`; duplicate ids fail the run. Output order and
ordering keys are deterministic.

## Lineage metadata and handoff ledger

`LineageMetadata` connects a row's prompt skeleton, family, taxonomy cell,
teacher task, artifact, generation batch, storyline, and revocation flag.
`LineageMetadata::from_sft_v2` and `from_sft_v1` build it from canonical
records; a missing lineage id derives deterministically from family, taxonomy
cell, and the placeholder-folded prompt skeleton.

`LineageLedger` registers entries at `generated` and advances them through
`imported`, `verified`, and `assembled`. Operations are fail-closed:

- identical registration or overlap is idempotent;
- a differing identity for the same lineage id is a collision;
- a populated context field is never overwritten with a different value;
- stages never regress, and `source_revoked` cannot be cleared;
- merging ledgers is order-independent and rejects conflicts without partial
  mutation;
- `to_canonical_json` produces a sorted handoff document whose fingerprint is
  stable across round-trips.

## Similarity metrics and pair classes

Each document view (full text, prompt, response, rejected response, dialogue,
scenario facts, coping actions, emotional reactions) is compared using:

- exact bytes;
- normalization (lowercase, punctuation and typographic quotes/dashes folded,
  apostrophes removed);
- superficial-slot folding (names, ages, locations, dates, and numbers become
  placeholders, so variants changing only those slots share a skeleton);
- content-token Jaccard (stopwords removed, polarity tokens retained);
- word 3-gram shingle Jaccard;
- `similarity` = mean of content-token and shingle Jaccard (content-token
  Jaccard alone when a text has no 3-grams);
- response-structure signature from opening tokens, closing tokens, sentence
  count, and length bucket to surface repeated response frames that a text hash
  misses.

Pair classes, checked in this order: `exact`, `normalized_duplicate`,
`superficial_variant`, `related_sibling`, `near_duplicate`,
`repeated_response_structure`, `review`, `distinct`. Structured views are
reported as supplementary similarity metrics; classification is driven by
full-text, prompt, and response overlap. This is a deterministic lexical proxy,
not an embedding-derived semantic judgment.

Candidate pairs come from an inverted content-token index (at least two shared
content tokens, or one for very short texts), exact/normalized/skeleton hash
maps, and shared lineage or storyline maps. Evaluated pairs are tracked so
synthetic capacity tests can verify the scan does not approach quadratic pair
generation.

## Grouped episode and session lineage checks

`validate_lineage_groups` groups documents by episode id (falling back to
storyline or document id) and also checks storyline, episode, and lineage split
cohesion. Findings:

- `lineage_collision`: an explicit lineage id maps to conflicting families or
  taxonomy cells (violation), or one prompt skeleton maps to multiple explicit
  lineage ids (review);
- `split_cohesion_violation`: sessions, storylines, or siblings span
  different splits (violation);
- `near_duplicate_history`: overlapping histories within a grouped
  episode/storyline (info for detected overlap, review for the gray band);
- `cross_session_contamination`: a fact or label cites evidence declared only
  in another session (violation);
- `contradictory_facts`: multiple active values for the same fact id (review);
- `invalid_supersession`: a superseded fact has no active successor, a
  supersession target is missing, or a fact supersedes an active predecessor
  without marking it superseded (review);
- `missing_evidence`: a fact or label cites an undeclared evidence id
  (violation);
- `unsupported_pattern_label`: a label has no valid same-session supporting
  evidence (violation).

Counterfactual siblings and sessions within one authorized split are allowed
and reported as `allowed_siblings`, not duplicates.

## Contamination quarantine and review queue

`source_ids` are resolved transitively: any document derived from an exposed
development/demonstration source or a revoked source inherits that status.
Quarantine reasons:

- `holdout_collision`: a training-side document overlaps an evaluation,
  sealed-benchmark, or retrieval reference;
- `exposed_source_derivative`: a non-development document derives from exposed
  material, including transitive derivatives;
- `exposed_development_material`: development-lane material is assigned to a
  non-development split;
- `revoked_source`: a document derives from a revoked source;
- `lineage_leak`: a sibling pair spans splits and the training member is
  flagged;
- `duplicate_in_training`: an exact or normalized duplicate inside training
  flags the redundant copy.

Near-duplicate and superficial training duplicates route to the review queue
with their related id, code, class, and similarity. Gray-band `review` pairs,
including cross-split ambiguous matches, are queued as unresolved rather than
silently admitted or removed.

## Report, sensitivity, and limits

The audit report includes corpus counts by lane, split, and family; repetition
and template-collapse metrics by lane and family; pair counts and top matches;
quarantine entries; review queue entries; allowed siblings; lineage findings;
threshold sensitivity rows; measured uncertainty (pairs within a 0.05 margin of
either cutoff, review queue size, sibling exemptions, flagged templates); and
explicit limitations.

The calibration fixture at
`crates/euthymia-diversity/tests/fixtures/calibration.v1.json` covers exact,
normalized, superficial, near-duplicate, repeated-response-structure,
changed-fact-sibling, gray-band review, holdout-collision, revoked-source,
exposed-derivative, template-collapse, and clean-control cases. Tests assert
zero mismatches at default thresholds and verify that shifting thresholds
surfaces false positives and missed overlaps instead of hiding them.

Synthetic scalability tests audit 1,000, 10,000, and 100,000 generated
documents without materializing a real dataset. The index and postings grow
linearly with corpus size (roughly a few kilobytes per document for the
current representation) and candidate pair evaluation stays far below
quadratic. That is synthetic capacity evidence, not a claim of production
throughput at every target.

## Limitations

- Semantic similarity is lexical, deterministic, and offline; it cannot prove
  behavioral or semantic equivalence.
- Slot folding uses English heuristics and curated lists; an entity appearing
  only as the first word of a sentence, or an activity not in the location
  list, may not fold.
- Classification does not override structured-view evidence, and a shared
  generic response frame can create a review entry that needs human judgment.
- Mislabeled lineage or storyline ids can exempt a real overlap, so allowed
  sibling links are reported for spot checks.
- Quarantine and review outputs are advisory; human adjudication remains
  required before any dataset assembly or release decision.
