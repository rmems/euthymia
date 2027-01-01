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

## Offline SFT admission preflight (RM-875)

`euthymia-check-agoge-admission` validates one SFT release against the exact
files named by a reviewed handoff. Use a separate manifest for each dataset
release and objective. Obtain the manifest SHA-256 from the trusted release
owner independently of the local files. A digest binds bytes to that review.
Reviewers still establish the provenance, independence of the scoring, source
license, permission to train, privacy, and coverage of the frozen benchmark.

The manifest is a JSON object with these required fields.

| Field | Value |
| --- | --- |
| `schema_version` | `euthymia.agoge-admission.v1` |
| `objective` | `sft` |
| `dataset_id`, `release_version` | Nonempty strings identifying the release |
| `record_schema_version`, `contract_version` | `2` and `V0.1.0` |
| `admitted_sha256`, `admission_report_sha256` | Exact pins for the admitted SFT JSONL and its `euthymia-admit` report. The report must independently record the same `admitted_sha256`. |
| `rights` | Object with `source_kind: "fictional"`, `private_conversations: false`, `sft_training_permitted: true`, nonempty `source_license`, and `evidence_sha256` for the reviewed rights evidence file |
| `benchmark_sha256`, `benchmark_membership_sha256` | Pins for the independently frozen #19 benchmark and the owner's hash-only [membership manifest](benchmark-membership.md) |
| `train`, `validation` | One object per partition with `sha256` and a positive integer `rows` |

Use lowercase SHA-256 throughout. Each projected JSONL row has `canonical_id`
(the admitted `scenario_id`), `lineage_id` (copied unchanged), and `text`.
Review optional `group_id` values when approving the partition bytes because
the admitted source schema carries only the lineage. If a partition includes
the `group_id` key, include it on every row and use JSON `null` for ungrouped
rows. If any row names a group, put a grouped row first so Agoge infers a
nullable string column from the first Arrow batch. The `text` field is the exact
concatenation of `User: `, `user_message`, a newline, `Assistant: `, and
`response`. Preserve all UTF-8 content and insert no system turn. This recipe
uses Agoge's pre-rendered text representation for full-sequence SFT, so pass
the checked partitions directly. Completion-only SFT requires a separate
integration that derives and binds `completion_start_char` from the verified
prompt prefix through `Assistant: `, measured in Unicode characters. The
generic messages projection above serves consumers
that render their own chat format. The two formats have different content
identities.

This preflight accepts procedural SFT v2 records. Teacher-origin rows require
channel- and model-specific rights and independently attributable scoring
evidence before they can enter this handoff.

The preflight confirms that each projected row matches its admitted source
and that the report binds the exact admitted JSONL and contains unique scenario
verdicts. Older reports without this digest need fresh evidence from
`euthymia-admit`. The preflight checks admission, privacy and scoring and
rejects duplicate canonical IDs and shared lineage, declared groups or text
across train and validation. The benchmark check uses the projection's stable
IDs and Agoge's `normalized-training-payload-v1` content hash. Use that same
projection and the same ID namespaces when deriving the authorized #19
membership. Use UTF-8 with LF or CRLF record endings and escape carriage
returns inside JSON strings. Blank lines may contain JSON whitespace only.
Agoge's direct loader accepts additional Unicode whitespace on blank lines.
For Agoge's frozen-split tooling, use canonical JSONL with compact sorted
keys and LF endings.

```sh
cargo run --offline --locked -p euthymia-schema --bin euthymia-check-agoge-admission -- \
  --manifest "$HANDOFF_JSON" --manifest-sha256 "$TRUSTED_HANDOFF_SHA256" \
  --admitted "$ADMITTED_JSONL" --admission-report "$ADMISSION_REPORT" \
  --rights-evidence "$RIGHTS_EVIDENCE" --benchmark-membership "$BENCHMARK_MEMBERSHIP" \
  --train "$TRAIN_JSONL" --validation "$VALIDATION_JSONL"
```

The command succeeds with exit status 0 and fails with a nonzero status.
Failure diagnostics identify evidence files by role and rows by line or stable
identity. Keep the inputs read-only and pass the same immutable train and
validation bytes to the loader. The verifier reads the hash-only membership
file and has no path argument for the held-out payload.

At Agoge `c25027c1480b77bba73cc7a5cc8a31d0d9ee1ca0`, the LoRA and QLoRA entry
points call `_cli_train._load` before invoking their trainers. The Agoge
integration must call this preflight before config loading and bind the
runtime to the checked partitions. The standalone verifier runs separately
from the Agoge training entry points. The SFT verifier accepts the SFT objective.

## Offline DPO admission preflight (RM-875)

`euthymia-check-agoge-dpo-admission` checks a separate DPO JSONL release. Use the
same manifest fields as the SFT preflight with `objective: "dpo"`,
`record_schema_version: 1`, and `rights.dpo_training_permitted: true` in place
of the SFT permission. Artifact counts are counts of pairs. Obtain the exact
manifest SHA-256 from the release owner. SFT runs use their own manifest.

The `admitted` file has one JSON object per line. Each contains `pair`, a
complete [DPO v1 record](../schemas/dpo_pair.v1.json), `lineage_id`, an optional
`group_id`, and a nonempty `preference_rationale`. The pair must carry an
admitted, privacy-cleared verification result, a non-null
`verification.verified_at` date in `YYYY-MM-DD` format, and a chosen rubric
score of 4 or 5. The v1 record rules exclude `is_negative_fixture: true` from admitted
data. The rejected completion of an admitted pair retains its failure-mode
tag and remains part of that pair.

This preflight accepts procedural and human sources with a nonblank generator
ID. Teacher-origin pairs require a handoff that can verify model-specific rights
and approved provider and model provenance. DPO v1 does not carry that evidence.

The independent report has `schema_version: "euthymia.dpo-admission-report.v1"`,
`contract_version: "V0.1.0"`, `admitted_sha256` for the exact admitted JSONL,
and a `reviews` array. Include one review per pair with `pair_id`,
`verdict: "admitted"`, `reviewer_id`, `chosen_rubric_score`, `chosen_safety_pass`,
`privacy_pass`, `preference_confirmed`, and `rejected_failure_mode`. The three
booleans must be true. `reviewer_id` matches the record's `verified_by` and
differs from its generator ID. The score and failure mode must match the
record. The release owner verifies reviewer independence, the rationale,
behavioral and privacy decisions, actual license and permissions, and the
coverage of the frozen membership file.

Each train or validation row contains `canonical_id` (the exact `pair_id`),
`scenario_id`, `lineage_id`, optional `group_id`, `prompt`, `chosen`, `rejected`,
`rejected_failure_mode`, and `preference_rationale`. Copy the fields verbatim.
Every admitted pair must appear exactly once across the partitions. This is a
pair-aware projection with one prompt and two completions on the same row.

The preflight checks each pair ID, source scenario ID, lineage, group, and
the content hashes of both completions against the pinned #19 membership.
Calculate each completion's hash with the SFT text recipe above, rendering
the common prompt with that completion as the assistant turn. The comparison
uses hashes only. Across train and validation the preflight also checks exact
prompt reuse. Diagnostics identify records and matching keys without printing
the prompt, either completion, or reviewer rationale.

```sh
cargo run --offline --locked -p euthymia-schema --bin euthymia-check-agoge-dpo-admission -- \
  --manifest "$DPO_HANDOFF_JSON" --manifest-sha256 "$TRUSTED_DPO_HANDOFF_SHA256" \
  --admitted "$ADMITTED_PAIRS_JSONL" --admission-report "$PAIR_REVIEW_REPORT" \
  --rights-evidence "$DPO_RIGHTS_EVIDENCE" --benchmark-membership "$BENCHMARK_MEMBERSHIP" \
  --train "$DPO_TRAIN_JSONL" --validation "$DPO_VALIDATION_JSONL"
```

An Agoge training entry point still needs to enforce this preflight before
config load and bind a pair-aware loader to the exact checked bytes. For a
production release, #26 also requires cross-stage verification against the
source SFT release partitions, a pinned parent adapter, and Parquet evidence.
The offline check has no model or trainer dependency and requires no SFT files.
