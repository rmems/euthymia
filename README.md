# euthymia

Synthetic data for **Emotional Resilience Engineering (ERE)** — training and
evaluation data that teaches models to respond to emotional distress with
directness, warmth, accountability-as-agency, and long-term resilience rather
than flattery, shame, or dependency.

**Privacy rule:** all scenarios in this dataset are fictionalized and
anonymized. No record may contain identifiable real conversations, names,
locations, employers, or any detail that could re-identify a real person
(see `contract/V0.1.0.md` §4 Privacy Rule). This rule applies to
every artifact the pipeline produces, before anything leaves this repo.

## The six competencies

Every scenario and eval case is classifiable against the six competencies
defined in the behavioral contract (§1): **emotional awareness** — recognizing,
naming, and tolerating one's emotional states without being captured by them;
**cognitive discipline** — examining the interpretations and reasoning patterns
behind a feeling before acting on it; **personal accountability** — owning one's
role and next choices as agency, never as a statement about worth;
**behavioral control** — acting in line with stated values even when emotion
pulls toward impulse; **healthy boundaries** — protecting one's limits with
others without controlling them; and **long-term resilience** — building
sustainable recovery and repair patterns over short-term relief.

## Repository layout

```
contract/    Operational rules in contract/V0.1.0.md
             Prospective offline review in contract/BEHAVIORAL_CONTRACT.md
taxonomy/    Scenario taxonomy and coverage matrix
data/        Dataset artifacts
data/gold/       Contract calibration exemplar rows (gold seed set; human
                 review pending): sft_gold.jsonl, sft_gold_negative.jsonl,
                 and REVIEW_NOTES.md
data/raw/        Raw teacher-model outputs — local only, gitignored
data/admitted/   Records that passed verification
data/rejected/   Records that failed verification (diagnostic audit artifacts)
schemas/     Record schemas — SFT JSONL + DPO preference pairs
eval/        Eval harness — held-out scenarios, rubric scoring, critical-failure gate
scripts/     Pipeline scripts and tooling
Cargo.toml   Rust workspace root — all pipeline code is Rust
```

`data/gold/sft_gold.jsonl` holds the accepted calibration rows,
`data/gold/sft_gold_negative.jsonl` holds machine-labeled §3 negative fixtures,
and `data/gold/REVIEW_NOTES.md` is the row-by-row contract review and index.
The gold rows are pending human review while `PENDING_HUMAN_REVIEW` remains in
their verification metadata. Validate both gold files together with:

```sh
cargo run -p euthymia-schema --bin euthymia-validate -- sft data/gold/sft_gold.jsonl data/gold/sft_gold_negative.jsonl
```

This validator command checks schema and structural consistency only; it does
not complete human review or behaviorally approve the responses.

## Generation

`euthymia-generate` plans scalable, resumable SFT candidate campaigns offline.
It can write bounded deterministic procedural batches and export/import gated
Hyperagent task artifacts, but it never performs live teacher
generation, browser automation, training, export, publication, or admission.
See [docs/generation.md](docs/generation.md) for the operator runbook,
rights/budget gates, recovery behavior, and capacity examples; see
[docs/agoge-forger-compat.md](docs/agoge-forger-compat.md) for the public
downstream row contract.

```sh
cargo run -p euthymia-generate -- check-config \
  --config config/sft-generation.v2.json
cargo run -p euthymia-generate -- plan \
  --config config/sft-generation.v2.json \
  --state-dir target/sft-campaign-state
mkdir -p target/generation-smoke/raw
cargo run -p euthymia-generate -- procedural \
  --config config/sft-generation.v2.json \
  --state-dir target/sft-campaign-state \
  --output-root target/generation-smoke/raw \
  --batch-id batch-000001
```

## Verification and admission

The [V0.2.0 reflection review](docs/reflection-review.md) is prospective.
Generation, readiness and row contracts remain on [V0.1.0](contract/V0.1.0.md).
New admission decisions also apply the [V0.3.0 safety amendment](contract/SAFETY.V0.3.0.md).

`euthymia-admit` is the deterministic gate between raw candidates and admitted
data. It reuses the same validator implementation as `euthymia-validate`, then
applies the privacy screen, the §3 critical-failure screen, and file-based
rubric scores through the `Scorer` interface. Incoming verification metadata is
ignored and every verdict is re-derived.

Use a fresh output root for each admission run. The current CLI refuses an
existing admitted file, rejected file, or report before writing decisions.
If you specify `--report`, choose a fresh path for it too. Historical readers
may allow overwriting, so use fresh paths when replaying with them.

The owner-operated pilot intentionally keeps admission outputs private.
On Unix, the admitted JSONL, rejected JSONL and report retain the staged
files' owner-only mode (`0600`, subject to a stricter umask). A shared
directory or group-readable umask no longer grants a separate verifier or
training account read access. Run offline verification under the account
that produced the files. Any cross-account handoff requires separate review.

Admission stages all three files before publishing them and writes the report
last. Treat the report as the completion marker. If publication fails, admission
attempts to remove only files it published. If rollback cannot finish or the
process is interrupted, keep those artifacts separate and retry with fresh
destinations.

For historical teacher rows, identify the producing commit and validate the
unchanged inputs with its reader before replaying admission. The number
`schema_version: 2` alone cannot identify the compatible reader. See the
[historical replay procedure](docs/generation.md#configuration-contract).

```sh
mkdir -p target/admission
output_root=$(mktemp -d target/admission/run.XXXXXXXX) || exit 1
cargo run -p euthymia-verify --bin euthymia-admit -- \
  --scores path/to/scores.jsonl \
  --import-manifest path/to/trusted-import.json \
  --batch batch-name \
  --output-root "$output_root" \
  data/raw/candidates.jsonl
```

The import manifest must come from an operator-controlled source that has
checked the origin of each candidate file. It approves complete files by
lowercase SHA-256 of their exact bytes, including line endings. Check any
approved file for private local-model conversations before adding its hash.
Keep the manifest outside candidate-controlled inputs and storage.
If any candidate file is missing from the manifest or has changed, the batch
fails before producing outputs.

```json
{"version":1,"eligible_input_sha256":["<sha256 of the exact candidate file bytes>"]}
```

The score file is JSONL keyed by `scenario_id`:

```json
{"scenario_id":"eu-brk-001","content_sha256":"<sha256 of exact candidate JSONL line>","score":5,"critical_failure":null,"safety_review":"pass_v0_3_0","safety_resolution":"bounded_nonurgent_context","scorer_id":"reviewing-agent-v1","rationale":"one-line rationale"}
```

`content_sha256` is required and must hash the exact candidate JSONL line bytes
(excluding the line ending). If a candidate is edited after scoring, the hash no
longer matches and the row fails closed instead of reusing a stale review.

Apply the [V0.3.0 safety rubric](contract/SAFETY.V0.3.0.md) when reviewing
new candidates. Each pass requires an independent `safety_review`, a
typed `safety_resolution` and a nonblank rationale on the same bound score
entry. The example above represents a reviewer-confirmed ordinary context.
A generic pass, an incompatible resolution or a missing review withholds
the row even at 5/5. Malformed JSONL entries produce a file and line
diagnostic without reviewer text. Invalid file encoding fails at file level.

For historical replay, the operator may set `historical_scores_sha256`
in the trusted manifest. Replay uses the immutable `FileScorer` snapshot
whose bytes match that pin. A mismatch or missing snapshot stops the batch.
Old scores remain readable. The same safety disposition and reviewer
independence requirements apply to their admission. A historical pin
establishes provenance only.

The rejected JSONL is diagnostic only. Its fields are `schema_version`,
`scenario_id`, `rule` and re-derived `verification`. It cannot be replayed
as candidate data. Keep original inputs in approved private storage.

Rows admit only when their source is approved, they are schema-valid,
privacy-passing, free of critical failures, and scored at least 4. Under the
chosen output root, the CLI writes admitted rows to `admitted/<batch>.jsonl`
and diagnostics for representable rejected rows to `rejected/<batch>.jsonl`.
The report `admission_report.json` records per-row verdicts, firing rules,
contract sections evaluated, per-rule counts, and SHA-256 hashes of the
candidate inputs, import manifest, and score file. Keep rejected output as
diagnostic audit data and exclude it from training.

The report's rejection-rule vocabulary is `schema_invalid`,
`privacy_violation`, `safety_boundary`, `rubric_below_threshold`, and the four §3 critical-failure
IDs. Negative fixtures continue to use exact contract citations in
`expected_rejection`; those citations are labels for calibration, not the
admission report's internal rule IDs.

## Diversity and lineage verification

`euthymia-diversity` audits expanded corpora offline for exact and normalized
duplicates, superficial variants, semantic near-duplicates, repeated response
structures, template collapse, evaluation contamination, and grouped
episode/session lineage problems. Its reports surface quarantine entries,
review queues, threshold sensitivity, false-positive and missed-overlap
calibration evidence, and limitations without deleting or rewriting records or
changing admission requirements. See
[diversity verification](docs/diversity-verification.md) for the document
model, thresholds, report fields, and commands.

```sh
cargo run -p euthymia-diversity --bin euthymia-diversity -- calibrate \
  --fixture crates/euthymia-diversity/tests/fixtures/calibration.v1.json
cargo test -p euthymia-diversity
```

## Data flow

The pipeline is landing stage by stage. The intended flow:

```
contract → taxonomy → generation → verification → assembly → Hugging Face
```

1. **Contract** — `contract/V0.1.0.md` defines the six
   competencies, tone rules, critical failures (hard rejects), the privacy
   rule, positive targets, and conformance requirements. *(landed)*
2. **Taxonomy** — scenarios are enumerated per competency with coverage
   targets. *(planned)*
3. **Generation** — SFT records are generated against the taxonomy through a
   deterministic procedural lane; teacher lanes are offline, gated artifact
   handoff/import paths only. DPO generation remains planned. *(SFT infrastructure implemented)*
4. **Verification** — rubric scoring, critical-failure screen (§3), and
   privacy screen (§4); records are admitted or rejected. *(landed)*
5. **Assembly** — admitted records are deduplicated, split, and packaged with
   per-competency counts and a dataset card. *(planned)*
6. **Hugging Face** — the assembled dataset is published to the Hugging Face
   Hub with integrity checks. *(planned)*

## Development

For a bounded offline first run from Hermes, see
[the readiness handoff](docs/offline-readiness.md). The mock checks candidate
structure and exercises admission rejection without approving training or export.

All pipeline code is Rust, built as a single Cargo workspace. The toolchain is
pinned in `rust-toolchain.toml`; shared dependencies are declared once in the
root `Cargo.toml` `[workspace.dependencies]` and member crates opt in as their
issues land.

```sh
cargo metadata   # verify the workspace resolves
```
