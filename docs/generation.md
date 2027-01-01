# SFT generation infrastructure and operator runbook

Issue #16 implements reusable campaign infrastructure only. It does not perform
live teacher generation, browser automation, scraping, undocumented API use,
training, publication, or admission. Every command in `euthymia-generate` is
offline: it reads local configuration, taxonomy, rights evidence, and artifacts;
it never reads credentials or opens a network connection.

Run commands from the repository root. The pinned Rust workspace resolves input
paths relative to that root.

## Trust boundaries

- Rows under `data/raw/` or a smoke output directory are candidates only. They
  are unreviewed, non-trainable, non-exportable, and non-publishable until the
  independent admission pipeline admits them.
- Procedural rows use fictional generalized templates. Do not add personal
  conversations, real individuals, or identifiable scenarios to prompts.
- Teacher output is raw generation. The teacher never decides correctness,
  quality, admission, cost, rights, or provenance.
- `hyperagent`, `openrouter`, `merge_gateway`, and
  `deepseek_api` are separate channels. Approval for one is never inherited by
  another.
- `live-teacher` intentionally fails closed. Any future live implementation
  needs explicit operator execution and separately reviewed route rights.


## Existing Hermes/OpenRouter request/replay route

The pre-existing bounded Hermes/OpenRouter path is preserved unchanged and is
documented in [offline-readiness.md](offline-readiness.md), including its exact
offline config check, request emission, replay, pinned endpoint/model,
unverified transport caveat, and fail-closed training/export behavior. That
path is a bounded compatibility surface, not the scalable campaign importer in
this runbook. It remains offline and independently rights-gated; this issue does
not inherit or broaden its permissions.

## Configuration contract

The checked-in calibration example is
[`config/sft-generation.v2.json`](../config/sft-generation.v2.json). Larger
capacity examples are
[`config/sft-generation.capacity-1000.example.json`](../config/sft-generation.capacity-1000.example.json)
and
[`config/sft-generation.capacity-100000.example.json`](../config/sft-generation.capacity-100000.example.json).
They are planning examples, not execution orders, cost estimates, or target
promises.

The owner controls:

- `campaign.target_candidates` and `campaign.batch_size`;
- taxonomy quota CSV paths;
- seed, generator ID, prompt/template versions, fixture date and timestamp;
- teacher provider, harness, channel, exact display model identity,
  optional model revision, and token bound per task;
- task/response/input/artifact byte and word bounds;
- budget currency/credit unit, per-campaign and per-batch ceilings, reserve per
  task, and owner-estimated cost per task in integer microcredits;
- pause thresholds for duplicate/rejected/quarantined rows plus toggles for
  missing provenance, unresolved training/export rights, and unreconciled usage.

Direct Hyperagent is primary. Set `teacher.channel`, `teacher.provider` and
`teacher.harness` to `hyperagent`. These identify the service the operator uses.
Only independently captured evidence can identify the serving provider.

Select one exact `teacher.model_identity` per campaign.

| Display label | Intended use |
| --- | --- |
| DeepSeek V4.1 Flash | Default for volume |
| DeepSeek V4.1 Flash 1214 | Separate selection |
| DeepSeek V4 Pro | Optional |
| DeepSeek V4 Flash | Optional |
| Mistral Large 4 | Independent family diversity |
| Kimi K3.1 Pro | Hard reasoning or coding |
| Kimi K3 | Optional |
| Kimi K2.6 | Optional |

Kimi K3 Fast is excluded. Keep each channel and model in its own campaign
with fresh state and output directories. Never pool rows across selections.
The updated schemas reject retired channel names and task packs. Preserve
old checkpoints for audit and start fresh after changing the config.

Use the v2 config and rights files for new campaigns. Start from the new
examples, transfer only reviewed planning and budget values, and reassess
permissions separately per model. Never copy a blanket channel approval.

The historical and current teacher formats share SFT schema version 2.
The current reader requires the direct `hyperagent` channel with an exact
picker label, and OpenRouter rows must carry
`deepseek/deepseek-v4.1-flash-1017`. Historical readers may expect
`hyperagent_web` or `hyperagent_mcp_thread` or accept older OpenRouter model
labels. Select the reader by the producing commit recorded with the artifacts.

For historical replay, use a separate checkout at that commit with its
matching config, rights and review inputs. Run its schema validator over the
original rows before admission, then use a fresh output root and report path.
Retain the original records, labels, hashes and decisions. A successful schema
check establishes compatibility with the selected reader. Rights and independent
admission still govern eligibility.

Export and import require `teacher.model_revision` and the model entry's
`expected_model_revision` to match exactly, including absence. For a first
authorized smoke without independent evidence, leave both unset and expect
quarantine. Once verified, pin both in a fresh campaign before issuance. Never infer 1017 from a label.
OpenRouter `deepseek/deepseek-v4.1-flash-1017` remains reference/fallback
only via the separate Hermes handoff. Its generation, distillation and
redistribution gates still lack reviewed route and serving-provider terms
snapshots and approvals.

Validate a configuration offline:

```sh
cargo run -p euthymia-generate -- check-config \
  --config config/sft-generation.v2.json
```

## Campaign planning and persistent state

Initialize or resume a campaign:

```sh
cargo run -p euthymia-generate -- plan \
  --config config/sft-generation.v2.json \
  --state-dir target/sft-campaign-state
```

The planner writes `quota-plan.json` in the state directory. It allocates
every nonzero family/competency taxonomy cell, preserves exact quotas at the
250-row calibration shape, and uses deterministic largest-remainder scaling for
larger targets. The offline tests exercise capacity planning for 250, 1,000,
5,000, 20,000, 50,000, and 100,000 candidates without materializing a corpus.
Generation and export operate one bounded batch at a time rather than loading a
whole campaign into memory. Capacity-planning tests cover up to 1,000,000
candidates; that is planning capacity, not proof of operational generation at
that scale. Synthetic checkpoint-resume tests currently provide operational
evidence at 1K, 10K, and 100K candidate capacity without generating a real
dataset. Checkpoint storage and the campaign-wide duplicate indexes still grow
linearly with committed candidates; larger production use needs measurement on
the operator's target hardware before being treated as proven capacity.

State is versioned and append-only:

- `campaign/checkpoint-NNNNNN.json` is the campaign manifest/checkpoint;
- `batches/<batch-id>/checkpoint-NNNNNN.json` is per-batch state;
- checkpoints are written through a temporary file and atomically renamed;
- task IDs, batch IDs, lineage IDs, artifact hashes, content hashes, budget
  entries, and statuses are stable across resume;
- changing the config, taxonomy, contract, template descriptor, or generation
  implementation makes resume fail closed. Create a new state directory or a
  reviewed versioned amendment instead;
- batch checkpoints commit before the campaign checkpoint that records their
  exact generation. Resume reconciles only missing or newer batch checkpoints
  instead of reparsing every committed batch. This is crash-window recovery,
  not protection against an operator or attacker editing checkpoint files in
  place;
- stateful CLI commands hold `.campaign.lock` exclusively for the whole load,
  validation, output publication, and checkpoint-commit operation. Concurrent
  CLI invocations serialize rather than committing from stale ledger snapshots.
  The lock is released when the process exits; do not edit checkpoint files or
  artifacts by hand while any command is running.

## Procedural lane: offline smoke

Use a disposable output root for the smoke. Do not use production raw/admitted
directories for test fixtures.

```sh
mkdir -p target/generation-smoke/raw

cargo run -p euthymia-generate -- procedural \
  --config config/sft-generation.v2.json \
  --state-dir target/sft-campaign-state \
  --output-root target/generation-smoke/raw \
  --batch-id batch-000001

cargo run -p euthymia-schema --bin euthymia-validate -- sft \
  target/generation-smoke/raw/batch-000001-procedural/candidates.jsonl
```

The batch directory contains compact LF JSONL candidates, a coverage report,
a diversity report, and `run.json`. Candidates carry schema version 2,
deterministic provenance,
taxonomy cell/hash, run ID, canonical content SHA-256, and
`verification.status = pending`. Re-running the same command with the same state
and configuration reproduces the same bytes in a fresh independent output root.
Re-running a committed batch into the same output directory is refused.

The diversity report counts exact prompts/responses, prompt/response template
combinations, and repeated long clauses. Procedural diversity is deliberately
bounded: it varies seed-selected curated axes such as trigger, duration,
recurrence, impact, coping behavior, focus, emotion, validation, guidance,
reflection, action, and closing. Exact diversity is high at the 250-row
calibration scale, but the finite clause inventory becomes increasingly visible
at larger scales. Procedural output is a controlled calibration/backbone lane,
not a substitute for teacher-generated or human-authored variety.

Omit `--batch-id` to select the first unfinished batch. A completed batch is
never rewritten. Output batches are assembled in a hidden staging directory and
atomically renamed only when complete. If interruption happens after that
rename but before the checkpoint is committed, the next run verifies every
output byte against deterministic regeneration and adopts the completed output
without rewriting it or duplicating accounting. If any byte differs, resume
fails closed rather than overwriting. Hidden `.*.tmp-*` staging directories may
be removed after confirming no process is using them. Completed checkpointed
work is not repeated.

## Hyperagent task-pack export

The operator uses Hyperagent directly. A pack does not authorize a run.

1. Review [model coverage](../rights/hyperagent-review.md) and record the
   approved terms, digest, approver and date for each permission separately
   under `channels.hyperagent.models[exact display label]` in a reviewed copy of
   [the registry](../rights/teacher-channels.v2.json). All checked-in entries
   block generation, training and export.
2. Select the same label and revision in the campaign config before planning.
   Use the same config throughout. Keep secrets out of both files.
3. Export one bounded pack:

   ```sh
   cargo run -p euthymia-generate -- export-hyperagent-tasks \
     --config config/sft-generation.v2.json \
     --state-dir target/sft-campaign-state \
     --output-root target/generation-smoke/raw \
     --rights path/to/reviewed-teacher-channels.json \
     --batch-id batch-000001
   ```

The export directory contains `task-pack.json`, `download-instructions.md`,
and `run.json`. Export requires exact-channel generation approval;
approval on OpenRouter, Merge Gateway, or the direct API is irrelevant to
`hyperagent`. Select the exact model entry. The config and registry
revisions must be identical or both unset. A batch with an exported pack cannot be issued
again, so retrying export does not duplicate tasks. The complete serialized
`task-pack.json` must fit `limits.max_input_bytes`; oversized packs fail before
output publication or checkpoint commitment even when every individual task fits
`limits.max_task_bytes`.

Budget reservation happens before the pack is written. An explicit
`reserve_per_task_microcredits` (including an owner-chosen zero) is the reserve
amount; otherwise the configured owner estimate is used. Ledger accounting is
integer microcredits. For ceiling
evaluation, independently observed usage for a batch replaces that batch's
outstanding reserve rather than double-counting it; observed usage above the
reserve becomes the batch liability. The local ledger can limit further
task-pack issuance, but direct Hyperagent execution cannot enforce provider-side
spend or guarantee a hard remote spending cap. The owner must observe usage
independently and reconcile it before issuing more packs. Unknown usage is a
blocking unknown, never zero. The exported batch checkpoint records the reserve
amount; if interruption occurs after that batch checkpoint but before the
campaign checkpoint, resume reconstructs the matching reserve before further
issuance and fails closed on inconsistent existing ledger evidence.

## Direct Hyperagent execution and download contract

Follow `download-instructions.md` exactly. In summary:

- start an independent Hyperagent thread for the batch or sub-batch;
- select the configured model exactly; do not use fallback, automatic routing,
  or mixed-model execution;
- run task prompts unchanged;
- use the batch artifact contract printed in `download-instructions.md` so
  Hyperagent wraps each unchanged model JSON record in the expected
  `euthymia-hyperagent-record-v1` envelope and produces the matching
  `euthymia-hyperagent-manifest-v1` manifest;
- do not send personal conversations or identifiable scenarios;
- download the original JSONL records artifact and manifest without editing,
  renaming content, reformatting, or converting line endings;
- if independent provider/checkpoint evidence is available in the documented
  JSON evidence envelope, download it unchanged as a separate file. Do not
  convert screenshots, console text, or undocumented responses into evidence;
  omit `--provider-evidence` and leave the import quarantined until a reviewed
  route adapter exists.

Multiple independent threads are supported. Partial results are supported:
import one original artifact, then import later original artifacts incrementally
for the remaining tasks. Do not merge or edit artifacts locally; the importer
must be able to verify the manifest hash and record count against exact bytes.

## Local Hyperagent artifact import

```sh
cargo run -p euthymia-generate -- ingest-hyperagent \
  --config config/sft-generation.v2.json \
  --state-dir target/sft-campaign-state \
  --output-root target/generation-smoke/raw \
  --batch-id batch-000001 \
  --task-pack target/generation-smoke/raw/batch-000001-export/task-pack.json \
  --records-jsonl path/to/original-records.jsonl \
  --manifest path/to/original-manifest.json \
  --rights path/to/reviewed-teacher-channels.json \
  --provider-evidence path/to/independent-provider-evidence.json
```

`--provider-evidence` may be omitted only for a quarantined raw import. Omitting
it does not make the rows trainable or exportable. When present, the evidence
must use schema `euthymia-hyperagent-provider-evidence-v1`, be independent
of the generated artifact, bind the exact artifact SHA-256, match the thread ID
and run ID when present, and match the exact configured/registered revision.
When the manifest omits the run ID, all records must agree on the optional ID.
That shared value is used for the evidence check, candidate provenance, and
import report. The original manifest bytes and digest are preserved. Thread-only
evidence is insufficient for a non-quarantined import: the exact records
artifact digest is required. Such insufficient evidence is not copied into
candidate provenance as valid evidence. Evidence with no revision claim, or a
revision claim without a configured/registered expectation, remains quarantined
rather than fail-open. A display model name is never revision evidence.

Import validates before writing candidates:

- exact task pack and canonical task/prompt hashes, including checked-point
  export issuance and the unchanged rights-registry hash used at issuance;
- strict LF-terminated bounded JSONL and manifest count;
- original artifact SHA-256 and expected filename;
- thread/run identity and timezone-aware timestamps;
- exact reported model identity and rejection of fallback/mixed-model content;
- no unknown envelope fields or teacher-injected provenance, cost, usage,
  revision, provider, or approval claims;
- duplicate artifact hashes, duplicate task IDs, duplicate record IDs, and
  normalized exact-content hashes across checkpoints (normalization trims and
  collapses Unicode whitespace, then hashes the exact serialized user/response
  pair);
- schema validation, privacy screen, lexical critical-failure screen, taxonomy
  binding, lineage/run IDs, rights status, and provenance hashes.

A failed import writes no candidate output. Successful rows remain raw schema v2
candidates with pending verification. Import output copies the original records,
manifest, and provider evidence byte-for-byte beside `candidates.jsonl` and
writes `run.json` with rights/eligibility/quarantine facts. Re-importing the
same final artifact is idempotent only after the incoming manifest, provider
evidence, and rights evidence have been validated and their digests match the
committed import. Altered evidence for unchanged JSONL is a conflict, not a
silent success. Importing a conflicting artifact for an already imported task
fails closed and remains visible in checkpoints/reports.

## Usage ledger and reconciliation

Reserve, retry-refusal, and rejection-audit timestamps are operational UTC
wall-clock timestamps. Candidate/task-pack provenance instead uses the
owner-pinned deterministic configuration timestamp so artifacts remain
reproducible. Record independently observed usage with integer microcredits.
Do not convert unknown usage to zero:

```sh
cargo run -p euthymia-generate -- record-usage \
  --config config/sft-generation.v2.json \
  --state-dir target/sft-campaign-state \
  --batch-id batch-000001 \
  --amount-microcredits 125000 \
  --currency-unit owner_credit \
  --source "operator invoice or console evidence reference" \
  --timestamp 2026-12-07T12:00:00Z
```

Omit `--amount-microcredits` when consumption is unknown. Unknown usage blocks
further task-pack issuance until explicit reconciliation:

```sh
cargo run -p euthymia-generate -- reconcile-usage \
  --config config/sft-generation.v2.json \
  --state-dir target/sft-campaign-state \
  --batch-id batch-000001 \
  --currency-unit owner_credit \
  --source "operator reconciliation note; no amount inferred" \
  --timestamp 2026-12-07T13:00:00Z
```

Currency units must match the owner-configured campaign unit. Reserves,
observed usage, unknown usage, and reconciliation are separate ledger events.
Cost-per-candidate is reported only as an exact observed-microcredit/imported
-count ratio when both are known; cost per admitted row remains null because
independent admission is outside this lane.

## Reports and stop/restart workflow

Write machine-readable telemetry (the command also prints a one-line readable
summary when `--output` is used):

```sh
cargo run -p euthymia-generate -- report \
  --config config/sft-generation.v2.json \
  --state-dir target/sft-campaign-state \
  --output target/generation-smoke/campaign-report.json
```

The report distinguishes planned, attempted, procedural-written, exported,
imported, schema-valid, duplicate, rejected, and pending-review rows. Here
`attempted` counts infrastructure-materialized procedural tasks plus issued
teacher tasks; it does not claim that the owner manually executed those teacher
tasks. `rejected`/`duplicates` conservatively count the rows contained in a
rejected artifact (or one validation unit when the artifact cannot even be
read), because artifact validation is fail-closed before row admission. The
report also includes batch statuses, taxonomy targets/completion/deficits
(quota coverage is deduplicated by shared `lineage_id`, so procedural and
teacher alternates for one slot do not count twice), exact-duplicate handling,
a versioned near-duplicate handoff to issue #20,
ledger state, remote-spend limitations, and the fact that independent
verification/admission is never inferred. `independently_verified` and
`independently_admitted` remain null unless a future reviewed input supplies
those results.

Stop conditions are owner-controlled through configuration ceilings and
operational review. The infrastructure stops issuance when a configured ceiling
would be exceeded or usage is unknown. Pause and do not issue more packs when
rights evidence is missing, provider/revision evidence is unresolved, artifact
validation fails, duplicate/conflict rates rise, quota deficits remain
unexplained, or observed cost is inconsistent with the owner estimate. Restart
by rerunning `plan` with unchanged inputs and then selecting the next unfinished
batch; do not edit checkpoints or artifacts by hand.

## Calibration and expansion policy

The 250-row configuration is a calibration pilot shape only. Larger target
examples are capacity demonstrations, not authorization. A real campaign should
be owner-initiated only after review of quality, rights, revision evidence,
cost, evaluation evidence, and downstream admission results. Staged expansion
sizes, credit allocation, timing, and whether to run at all remain owner
decisions outside this implementation.

## Template set v2 (request-conditioned replies)

`config/sft-generation.template-v2.json` selects the separately versioned
template set `templates/sft/v2` with the same seed, taxonomy cells and
calibration shape as v1. It drops the mandatory advice question and the fixed
five-part reply in favour of five deterministic request modes (listening only,
request for feedback, pressure to agree, an already sound choice, and a genuine
need for practical action) and brief mode-conditioned replies. v1 configs and
outputs are unchanged. The v2 report adds prompt-ending frequency, reply length
and structure, template reuse and human-relevance status to
`diversity-report.json`. Offline fixtures and the exact boundary pending the
RM-2708 taxonomy expansion are documented in
[template-set-v2.md](template-set-v2.md).

## What remains owner-configured

Before a calibration campaign, obtain separate authorization for one bounded
direct smoke, run independent admission and retain its report. The remaining
operator responsibilities include the following.

- live Hyperagent account/session and direct operation;
- written channel-specific rights approval and its provenance;
- exact provider/checkpoint evidence capture;
- teacher model/revision selection for a real campaign;
- budget amounts, stop timing, and reconciliation evidence;
- reviewer/rubric scores, human review, independent admission (#17), DPO (#18),
  held-out evaluation (#19), final dedup/splits/assembly (#20), publication
  (#21), and the Agoge-Forger manifest handoff (#26).
