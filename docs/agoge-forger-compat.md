# Agoge-Forger compatibility for Euthymia SFT rows

This note is the public row-level compatibility contract between Euthymia and
[Agoge-Forger](https://github.com/rmems/agoge-forger). Issue #16 owns the Euthymia
row schema and provenance needed by a future admitted export. Issue #26 remains
the owner of the complete admission-manifest and dataset handoff.

## Source-of-truth row

Euthymia generated candidates use `schemas/sft_record.v2.json`. The row is a
versioned JSON object, not an opaque text blob. The fields relevant to a
post-training consumer are:

- `schema_version` — exact schema major version (`2` for generated candidates);
- `scenario_id` and `lineage_id` — stable row and lineage identity;
- `family`, `primary_competency`, `secondary_competencies`, `difficulty`,
  `life_stage`, `relationship_context`, and `setting` — stratification and audit
  metadata;
- `user_message` and `response` — the conversation content;
- `provenance` — generator/teacher identity, prompt version, generation
  surface, seed when applicable, taxonomy cell/hash, run ID, canonical content
  hash, and teacher artifact evidence;
- `verification` — independent verification outcome. Raw generation remains
  pending and is not a training row.

The canonical content hash is part of the schema. It is computed over canonical
JSON for the record content with verification metadata and the hash field
itself excluded, as implemented by `euthymia-schema`. This gives Agoge-Forger a
stable way to bind a consumed row back to the exact admitted source row.

## Public Agoge projection

Agoge-Forger's current generic JSONL consumer accepts rows in one of its public
formats (`messages`, `instruction`, or `text`) and normalizes them to training
text. Euthymia v2 rows intentionally keep `user_message` and `response` as
separate schema fields so behavioral verification, taxonomy validation, privacy
screens, and provenance checks can address the exact contract row.

The versioned public projection for training consumption is therefore:

```json
{
  "messages": [
    {"role": "user", "content": "<exact user_message>"},
    {"role": "assistant", "content": "<exact response>"}
  ]
}
```

Rules for that projection:

1. Use only independently admitted rows; never project raw `data/raw/`
   candidates or teacher artifacts directly.
2. Copy `user_message` and `response` byte-for-byte as UTF-8 strings. Do not
   paraphrase, redact, reorder, truncate, or repair them during projection.
3. Do not invent a system message. If a future training recipe needs one, that
   recipe belongs to the reviewed training configuration, not the dataset row.
4. Bind the projection to the source row in the handoff manifest with
   `schema_version`, `scenario_id`, `lineage_id`, `provenance.content_sha256`,
   `provenance.run_id`, and the admitted-file SHA-256.
5. Preserve stratification metadata in the handoff manifest or sidecar rather
   than repeating it inside every training message.
6. Reject ambiguous or mismatched source rows instead of guessing; an admitted
   row must already have passed the Euthymia schema validator and independent
   admission pipeline.

Because this projection is public and versioned, it is not a private translation
layer. The full manifest schema, frozen split membership, digest pinning, and
release/replay evidence are deliberately outside #16 and belong to #26.

## Provenance needed downstream

For teacher-generated rows, `provenance.teacher` records the channel, original
task/prompt/task-pack/artifact/manifest hashes, thread/run identity,
timezone-aware generation timestamp, reported model identity, independently
evidenced model revision, provider evidence hash/source, and rights evidence
hash/source. These fields are designed so Agoge-Forger can audit exactly which
admitted source produced a training projection. The teacher may not inject
these claims itself; Euthymia constructs them only after validating original
artifacts and external evidence.

Unresolved rights, unresolved revision/provider evidence, fallback or mixed
model output, missing timestamps, hash mismatches, duplicate/conflicting
content, and raw pending rows fail closed before any training projection.


## Multi-turn dialogue projection

Multi-turn rows use `schemas/dialogue_record.v1.json` and remain a separate
record family from single-turn SFT v1/v2 rows. Do not flatten an entire
trajectory into one training row. Project only each `scored_turns` entry:

```json
{
  "messages": [
    {"role": "user", "content": "<authorized prefix user content>"},
    {"role": "assistant", "content": "<authorized prefix assistant content>"},
    {"role": "assistant", "content": "<exact target_event_id content>"}
  ]
}
```

Use `euthymia_verify::dialogue::render_scored_turn` to render the prefix and
target; it fails closed when `authorized_prefix_event_ids` is not the exact
earlier branch history. Never include later events, sibling-branch events,
scores, assertions, or rejected alternatives in the rendered prefix.

Bind each projected row in the handoff manifest with `schema_version`,
`dialogue_id`, `lineage_id`, `branch_id`, `target_event_id`,
`authorized_prefix_event_ids`, `provenance.content_sha256`,
`provenance.run_id`, and the admitted-file SHA-256. Keep fork branches and
later sessions in the same lineage group; do not score the same shared prefix
target more than once. Only independently verified rows may be projected; raw
candidates and labeled negative fixtures are never projected. Final assembly
and dataset handoff remain in the existing dataset-assembly lane.
