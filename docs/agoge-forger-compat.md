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
| `admitted_sha256`, `admission_report_sha256` | Exact pins for the admitted SFT JSONL and its `euthymia-admit` report |
| `rights` | Object with `source_kind: "fictional"`, `private_conversations: false`, `sft_training_permitted: true`, nonempty `source_license`, and `evidence_sha256` for the reviewed rights evidence file |
| `benchmark_sha256`, `benchmark_membership_sha256` | Pins for the independently frozen #19 benchmark and the owner's hash-only [membership manifest](benchmark-membership.md) |
| `train`, `validation` | One object per partition with `sha256` and a positive integer `rows` |

Use lowercase SHA-256 throughout. Each projected JSONL row has `canonical_id`
(the admitted `scenario_id`), `lineage_id` (copied unchanged), and `text`. Copy
any release-declared `group_id` unchanged. Learner-facing text is the exact
concatenation of `User: `, `user_message`, a newline, `Assistant: `, and
`response`. Preserve all UTF-8 content and insert no system turn. This recipe
uses Agoge's pre-rendered text representation, so pass the checked
partitions directly. The generic messages projection above serves consumers
that render their own chat format. The two formats have different content
identities.

The preflight requires every admitted SFT scenario in exactly one partition.
It confirms that each projected row matches its admitted source and that the
source and report agree on admission, privacy and scoring. It
rejects duplicate canonical IDs and shared lineage, declared groups or text
across train and validation. The benchmark check uses the projection's stable
IDs and Agoge's `normalized-training-payload-v1` content hash. Use that same
projection and the same ID namespaces when deriving the authorized #19
membership. Use canonical JSONL (compact sorted keys, UTF-8 and LF) if the
partitions also enter Agoge's frozen-split tooling.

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

### Gate an Agoge SFT configuration

Use the Python environment that provides Agoge and a trusted build of the
SFT verifier. From the Euthymia repository root, this command checks a local
handoff and loads an Agoge config. It requires no model, tokenizer or GPU.

```sh
cargo build --locked --offline -p euthymia-schema --bin euthymia-check-agoge-admission
python scripts/agoge_sft_gate.py --config "$AGOGE_YAML" \
  --verifier target/debug/euthymia-check-agoge-admission \
  --manifest "$HANDOFF_JSON" --manifest-sha256 "$TRUSTED_HANDOFF_SHA256" \
  --admitted "$ADMITTED_JSONL" --admission-report "$ADMISSION_REPORT" \
  --rights-evidence "$RIGHTS_EVIDENCE" --benchmark-membership "$BENCHMARK_MEMBERSHIP" \
  --train "$TRAIN_JSONL" --validation "$VALIDATION_JSONL"
```

On Windows the verifier has an `.exe` suffix. A successful check ends after
config load. The CLI's temporary copies expire on exit. Starting a separate
Agoge command on the original paths requires a new check.

For an in-process consumer, import `SftHandoff` and `admitted_sft_inputs`
from [agoge_sft_gate.py](../scripts/agoge_sft_gate.py). Construct the handoff
with the release arguments above, using `pathlib.Path` for paths.

```python
from agoge_forger.data.datasets import iter_normalized_rows

with admitted_sft_inputs(config_path, handoff, verifier=verifier_path) as inputs:
    for line, row in iter_normalized_rows(inputs.config.dataset_path):
        consume_train_row(row)
    for line, row in iter_normalized_rows(str(inputs.validation_path)):
        consume_validation_row(row)
```

Streaming the rows inside the context leaves no Arrow cache. If your consumer
uses Agoge's `load_jsonl_dataset`, each temporary JSONL path generates a new
Arrow cache key. Start that consumer with its own disposable cache, as below.
The child process exits and releases its file handles before cleanup.

```sh
(
  set -e
  HF_DATASETS_CACHE="$(mktemp -d)"
  export HF_DATASETS_CACHE
  trap 'rm -rf -- "$HF_DATASETS_CACHE"' EXIT
  python your_sft_consumer.py
)
```

The gate runs Rust admission first. Only a successful verifier returns
the reviewed partition hashes via `--print-partition-pins`. The gate
rehashes both JSONL files as it copies them into a private temporary
directory and makes the copies read-only. Only then does it invoke Agoge's
`load_config`. The YAML's
`dataset_path` must resolve to the supplied training partition and its
`dataset_text_field` must be `text`. Inside the context the config points
at the verified training copy. The separate validation path points at the
verified validation copy. The loader reads JSONL for both v1 and v2
handoffs. V2 still requires Parquet parity during admission.

### Start LoRA or QLoRA from a reviewed Euthymia release

Use `scripts/agoge_train.py` for Euthymia training. Install the two trusted
verifier binaries from this revision on the launcher’s PATH. Supply a reviewed
Agoge freeze with the canonical `splits/{train,validation,held_out}.jsonl`
layout. Obtain its manifest pin independently, along with the SFT handoff pin.
The frozen train and validation hashes, counts and release version must match
the handoff. Agoge also requires the model’s immutable revision in the YAML.

```sh
cargo build --locked --offline -p euthymia-schema --bins
export PATH="$PWD/target/debug:$PATH"
python scripts/agoge_train.py train-lora --config "$AGOGE_YAML" \
  --manifest "$HANDOFF_JSON" --manifest-sha256 "$TRUSTED_HANDOFF_SHA256" \
  --admitted "$ADMITTED_JSONL" --admission-report "$ADMISSION_REPORT" \
  --rights-evidence "$RIGHTS_EVIDENCE" --benchmark-membership "$BENCHMARK_MEMBERSHIP" \
  --train "$TRAIN_JSONL" --validation "$VALIDATION_JSONL" \
  --split-manifest "$AGOGE_SPLIT_MANIFEST" --split-manifest-sha256 "$TRUSTED_SPLIT_SHA256"
```

Select `train-qlora` for Agoge’s QLoRA runner. Both commands launch real
training after verification. The config-only gate above checks the handoff and YAML. Only the training
launcher verifies the frozen split and its internal holdout.
The training launcher verifies the SFT release before opening the YAML and
checks Agoge’s internal holdout against #19’s hash-only membership before
staging the freeze. Keep that internal shard separate from the external #19
benchmark. The command needs no #19 payload. It copies the reviewed manifest
and all three Agoge partitions into a private temporary directory, rechecks
each digest during the copy, and keeps the snapshot alive until the native
runner returns. Agoge validates its full membership audit there, computes
producer provenance from the frozen manifest, and trains on the train partition.
Use a fresh adapter output directory outside Agoge?s entire `runs/` metadata
tree and disable checkpoint resume. Use a single directory name for `run_name`. Both directories are reserved
exclusively. Choose a fresh run name even when changing the adapter output root. The launcher
writes the SFT objective and both reviewed manifest digests to
`euthymia_handoff.json` there before dispatch. Agoge includes that file in the
completed adapter index. A sidecar alone records authorization to start a run.
The current SFT handoff supports procedural rows. Teacher-origin rows require
separate, model-specific distillation rights and independent review evidence.

`train-dpo` accepts the same handoff and config arguments with a pair release,
omitting both split-manifest arguments. It runs the DPO verifier and exits
with a nonzero status even for clean pairs. The supported Agoge revision
provides no pair-aware training command. DPO pairs never enter either SFT
runner.

The enforcement boundary is the Euthymia launcher. Direct calls to the generic
[Agoge CLI](https://github.com/rmems/agoge-forger/blob/3f8ad18be6cc65eab2362493ec03b3460639f760/src/agoge_forger/_cli_train.py)
still use Agoge’s own admission rules. Its frozen split loader requires POSIX
descriptor-relative file access. Use Linux or WSL for the native training path.

The default Rust suite skips the Python integration tests. To run them,
set `EUTHYMIA_AGOGE_PYTHON` to a local Agoge interpreter with its
`datasets` dependency to run the consumer fixture against real config and
JSONL loaders.

```sh
cargo test --locked --offline -p euthymia-schema --test agoge_admission loads_real_agoge_config -- --include-ignored
```

On Linux or WSL, use an Agoge interpreter with the full training dependencies
to exercise native frozen-split validation and both SFT runners on CPU.

```sh
cargo test --locked --offline -p euthymia-schema --test agoge_admission native_lora_and_qlora -- --include-ignored
```

## Offline DPO admission preflight (RM-875)

`euthymia-check-agoge-dpo-admission` checks a separate DPO JSONL release. Use the
same manifest fields as the SFT preflight with `objective: "dpo"`,
`record_schema_version: 1`, and `rights.dpo_training_permitted: true` in place
of the SFT permission. Artifact counts are counts of pairs. Obtain the exact
manifest SHA-256 from the release owner. SFT runs use their own manifest.

The `admitted` file has one JSON object per line. Each contains `pair`, a
complete [DPO v1 record](../schemas/dpo_pair.v1.json), `lineage_id`, an optional
`group_id`, and a nonempty `preference_rationale`. The pair must carry an
admitted, privacy-cleared verification result and a chosen rubric score of
4 or 5. The v1 record rules exclude `is_negative_fixture: true` from admitted
data. The rejected completion of an admitted pair retains its failure-mode
tag and remains part of that pair.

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
If the admitted envelope includes `sft_scenario_id` for an extended SFT v2
identifier, copy that field too. Both IDs participate in benchmark and
partition checks.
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
config load and bind a pair-aware loader to the exact checked bytes. The
standalone admission command requires only the DPO release evidence.

## Verifying Parquet parity

For a release distributed in both formats, use `euthymia.agoge-admission.v2`
in the reviewed manifest. The SFT and DPO commands above use the same
arguments. Keep the admitted sources, JSONL projections and all their
existing evidence. In each partition add a `parquet` object alongside the
JSONL digest and shared row count. For example, the two partition entries
have this shape (replace the placeholders with independently reviewed pins).

```json
{
  "train": {
    "sha256": "<train JSONL SHA-256>",
    "rows": 10,
    "parquet": {"file": "train.parquet", "sha256": "<train Parquet SHA-256>"}
  },
  "validation": {
    "sha256": "<validation JSONL SHA-256>",
    "rows": 2,
    "parquet": {"file": "validation.parquet", "sha256": "<validation Parquet SHA-256>"}
  }
}
```

Place both regular files beside their own release manifest using the exact
names shown. The verifier checks each Parquet file's digest and decodes
those same bytes. It compares the count, row order and every projected
field against the admitted JSONL in that partition. Column order may
differ. Use flat UTF-8 string columns. A missing optional `group_id` or
DPO `sft_scenario_id` is equivalent to a null in that column. DPO keeps
the prompt, both completions, failure mode and rationale on one row.
The reader supports uncompressed, Snappy and Zstandard data and holds one
compressed partition in memory at a time. A mismatch reports the partition
and, for a row difference, the reference JSONL line.

Use v1 for JSONL-only releases. The pinned version determines the checks
in standalone and parent mode. A v2 release requires both Parquet files.
SFT and DPO can adopt v2 independently.

## Offline parent SFT and adapter binding

For a DPO run with a parent SFT adapter, append the `parent` subcommand to
the DPO preflight above. This verifies the two independent release manifests
and their inputs. Both releases must name the exact same #19 benchmark and
hash-only membership manifest. The parent SFT release retains its own version,
permissions and immutable partitions across DPO revisions.

Obtain the binding SHA-256 from the reviewed DPO run metadata and the release
manifest pins from their owners. The binding is a JSON object with these
required fields.

| Field | Value |
| --- | --- |
| `schema_version` | `euthymia.agoge-dpo-parent.v1` |
| `dpo_manifest_sha256`, `sft_manifest_sha256` | Exact pins for the separately versioned DPO and parent SFT handoffs |
| `parent_run_id` | Nonempty SFT run identity recorded by the reviewer |
| `sft_split_manifest_sha256` | Exact pin for Agoge's frozen parent `split_manifest.json` |
| `artifact_index_sha256` | Exact pin for Agoge's reviewed parent `artifact_index.json` |
| `base_model_name_or_path`, `revision` | DPO's intended base model and its immutable revision as 40–64 lowercase hex characters |

Supply the original [Agoge frozen split manifest](https://github.com/rmems/agoge-forger/blob/c25027c1480b77bba73cc7a5cc8a31d0d9ee1ca0/docs/frozen_split_and_eval_contracts.md).
The verifier compares `agoge.split-manifest.v1` fields with the SFT handoff.
`source.dataset_version` must equal `release_version`. The `sha256` and
`record_count` of `splits.train` and `splits.validation` must match the
respective JSONL pins and row counts. Use the same canonical bytes for both
contracts. Agoge still validates the full split schema and member audit.
This check never follows paths from the split manifest or opens held-out data.

The [Agoge artifact index](https://github.com/rmems/agoge-forger/blob/c25027c1480b77bba73cc7a5cc8a31d0d9ee1ca0/docs/contracts/artifact_index.md)
must name the same base model and revision in `producer_provenance`.
`training_split_name` must be `train`, `training_split_manifest_sha256` must
match the reviewed split manifest pin, and `training_split_sha256` must
match the exact SFT train JSONL. Reviewers establish that this index and
the SFT run ID belong to the same training run.

Keep `artifact_index.json`, `adapter_config.json` and `adapter_model.safetensors`
at the root of the supplied adapter directory. The verifier checks the two
selected files' indexed sizes and digests. Supply regular files. The layout
check rejects duplicate paths, mixed model layouts and unsafe weight names
in the index. Agoge must also check the directory for unindexed conflicting
files and verify the full bundle.
The config must explicitly name the same base and revision and declare
`LORA` for `CAUSAL_LM`.

Parent mode reads the safetensors header and hashes the payload from the
same open file. It checks unique tensor names, contiguous offsets, dtype
sizes and exact payload length. The supported layout is a uniform-rank
linear LoRA adapter. Every module present must have a nonempty
`.lora_A.weight` matrix shaped `[r, input_width]` and a
`.lora_B.weight` matrix shaped `[output_width, r]`. Each pair must have a
matching F16, BF16 or F32 dtype, with `r` taken from the pinned adapter
config. Rank overrides and other tensor layouts fail preflight. Agoge
still needs the base model's expected module inventory and dimensions to
establish that the adapter can load. This offline check does not evaluate
tensor values or load weights into a model.

For a pair derived from a released SFT scenario, retain the source lineage.
Use the original `scenario_id` directly for three-digit IDs. The frozen DPO
v1 pair schema only accepts three digits. For longer SFT v2 IDs, put the
full ID (for example, `eu-brk-500001`) in `sft_scenario_id` on the admitted
envelope and projection. Keep a distinct three-digit ID in the pair's family
for the v1 record. The extended ID must exist in the parent release, and
the shorter ID cannot also name a released SFT scenario. Never truncate a
source ID to infer a relationship.

Shared IDs, lineages, declared groups, exact prompts and either completion's
canonical text hash must land in the same partition across SFT and DPO.
Distinct SFT examples may share a prompt across splits only if the DPO
release never uses that prompt. Release review establishes derivation when
none of these keys match. Errors identify file roles, split conflicts and
pair IDs without printing conversation text or review rationales.

```sh
cargo run --offline --locked -p euthymia-schema --bin euthymia-check-agoge-dpo-admission -- \
  --manifest "$DPO_HANDOFF_JSON" --manifest-sha256 "$TRUSTED_DPO_HANDOFF_SHA256" \
  --admitted "$ADMITTED_PAIRS_JSONL" --admission-report "$PAIR_REVIEW_REPORT" \
  --rights-evidence "$DPO_RIGHTS_EVIDENCE" --benchmark-membership "$BENCHMARK_MEMBERSHIP" \
  --train "$DPO_TRAIN_JSONL" --validation "$DPO_VALIDATION_JSONL" \
  parent --binding "$PARENT_BINDING_JSON" --binding-sha256 "$TRUSTED_PARENT_BINDING_SHA256" \
  --sft-manifest "$SFT_HANDOFF_JSON" --sft-manifest-sha256 "$TRUSTED_SFT_HANDOFF_SHA256" \
  --sft-admitted "$ADMITTED_SFT_JSONL" --sft-admission-report "$SFT_ADMISSION_REPORT" \
  --sft-rights-evidence "$SFT_RIGHTS_EVIDENCE" --sft-train "$SFT_TRAIN_JSONL" \
  --sft-validation "$SFT_VALIDATION_JSONL" --sft-split-manifest "$SFT_SPLIT_MANIFEST" \
  --adapter-dir "$ADAPTER_DIR"
```

Agoge must require this check for parented DPO before config load and bind
the run to the verified base revision, adapter files, and DPO partition
bytes. A release using Parquet must bind its loader to the verified
Parquet bytes. Authorized production benchmark membership and validation of
production artifacts remain release requirements.

### Verify a runtime adapter load on CPU

Use `schema_version: "euthymia.agoge-dpo-parent.v2"` in the reviewed parent
binding and add `base_config_sha256`, the SHA-256 of the base model's original
`config.json` at the named immutable revision. The release reviewer establishes
that association. Pass `--base-config /path/to/config.json` at the end of the
parent command above. A v2 binding requires this runtime check. V1 retains its
existing structural check.

Set `EUTHYMIA_RUNTIME_PYTHON` to a trusted local Python executable with CPU
PyTorch, Transformers, PEFT and safetensors installed. It defaults to `python`.
The check needs RAM for one FP32 base model and temporary disk space for the
adapter. It creates a private snapshot of the base config, adapter config and
weights, verifies those bytes, and gives the loader only that snapshot. Hub
access and remote model code are disabled.

The probe instantiates a causal LM from config with seeded, untrained base
weights. It loads the reviewed adapter through PEFT, checks that every declared
target exists, compares the full set of loaded adapter tensors and their values
with the safetensors file, and runs a two-token CPU forward pass. This path
supports built-in, unquantized causal LMs and uniform-rank LoRA with explicit
module names. A missing module, incompatible dimension, unused tensor or
nonfinite result fails verification.

Run the runtime fixtures, including the real PEFT load, with this command.

```sh
cargo test --locked --offline -p euthymia-schema --test dpo_admission parent::runtime -- --include-ignored
```

The fixture needs no base checkpoint, tokenizer, training rows from a release,
or held-out prompts. Success establishes compatibility with the pinned
architecture in the local runtime. Agoge's training entry point still owns
verification of the actual base checkpoint and enforcement before trainer init.
