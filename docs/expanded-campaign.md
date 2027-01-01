# Owner-operated expanded generation campaign

The expanded campaign planner and reporting commands are offline planning and
evidence tools. They cover the four dataset objectives tracked by RM-2713:
single-turn SFT, multi-turn SFT, DPO preference pairs, and independent
evaluation candidates. They never initiate live generation, spend credits, read
credentials or accounts, open a network connection, access a browser, scrape, or
treat planning targets as execution orders.

The checked-in example is
[`config/expanded-campaign.v1.example.json`](../config/expanded-campaign.v1.example.json).
Its targets match the RM-2713 planning table (10,500 initial candidates and
67,000 mature candidates in total) and are owner planning targets, not budget
commitments or authorization. The blocking-gate entries and closed/open status
in that example are a template; the owner records current status in the copy
used for a real campaign.

## Trust boundaries

- A plan is always marked `planning_only: true` and
  `live_generation_authorized: false`. Neither status can be raised by the
  planner.
- Written owner authorization is a separate file passed with
  `--authorization`, not a field inside the campaign config. A plan without
  authorization still records the deterministic batch schedule and fail-closed
  readiness reasons, but preparation is incomplete and no calibration slice
  may be issued.
- Blocking infrastructure and safety gates are open until each is recorded as
  closed or explicitly waived in writing with an approver, date, and rationale.
  Open gates make preparation incomplete.
- Imported rows remain raw, non-trainable, non-exportable, and non-publishable.
  A campaign report never invents independently admitted counts. Admission,
  DPO assembly, held-out evaluation, deduplication/splits/assembly, publication,
  and Agoge-Forger handoff remain the separate downstream gates (#17–#21, #26).
- The expanded campaign does not replace the existing per-batch
  `euthymia-generate` export/ingest path. Every batch continues to use the
  existing rights-registry, budget-reserve, reserved-artifact, and
  fail-closed import validation. The first live batch is the calibration slice
  below.

## Configuration contract

```json
{
  "schema": "euthymia-expanded-campaign-config-v1",
  "generated_at": "2026-12-31",
  "objectives": [
    {
      "objective": "single_turn_sft",
      "initial_expansion_target": 5000,
      "mature_corpus_target": 30000,
      "batch_size": 50
    }
  ],
  "calibration": {
    "informed_by": "RM-2688",
    "objective": "single_turn_sft",
    "slice_candidates": 250,
    "require_measurement_before_scaled_batches": true
  },
  "blocking_gates": [
    {
      "issue": "RM-2710",
      "description": "expanded procedural and DeepSeek generation infrastructure",
      "state": "open"
    }
  ]
}
```

Validation is fail-closed and rejects unknown fields:

- all four objectives (`single_turn_sft`, `multi_turn_sft`,
  `dpo_preference_pairs`, `independent_evaluation`) must appear exactly once;
- targets must be positive, within the validated 1,000,000 planning ceiling,
  and `mature_corpus_target >= initial_expansion_target`;
- `batch_size` must be in `1..=1000` and must not exceed the initial target;
- calibration must require measurement before scaled batches continue;
- the calibration objective must be a configured objective, its
  `slice_candidates` must be positive, no larger than the initial target, and
  an exact multiple of that objective's `batch_size`;
- every blocking gate names a unique issue and description. An `open` or
  `closed` gate must not carry a waiver. A `waived` gate requires nonblank
  `rationale` and `approved_by` plus a real `approved_at` calendar date.

Planning targets are planning values only. Changing the config changes the
deterministic batch schedule and derived hashes, so use a fresh state directory
or record an explicit reviewed amendment instead of editing previous plan
output.

## Separate owner authorization

The owner supplies a separate written authorization file. It records the exact
route, model identity/revision, rights terms, budget ceilings, maximum batch
size, execution window, authorized objectives, and artifact-retrieval
procedure. Do not put credentials, account tokens, or secrets in the file.

```json
{
  "schema": "euthymia-expanded-campaign-authorization-v1",
  "authorized_by": "owner account",
  "authorized_at": "2026-12-31T18:00:00Z",
  "written_reference": "reference to the separate written authorization",
  "authorized_objectives": [
    "single_turn_sft",
    "multi_turn_sft",
    "dpo_preference_pairs",
    "independent_evaluation"
  ],
  "max_batch_size": 50,
  "teacher": {
    "provider": "hyperagent",
    "harness": "hyperagent",
    "channel": "hyperagent",
    "model_identity": "DeepSeek V4.1 Flash",
    "model_revision": null,
    "token_bound_per_task": 2000
  },
  "rights_basis": {
    "basis": "owner-operated direct Hyperagent generation under reviewed terms",
    "terms_reference": "rights/hyperagent-review.md#flash",
    "terms_sha256": "<lowercase SHA-256 of the reviewed terms snapshot>",
    "review_reference": "rights/hyperagent-review.md"
  },
  "budget": {
    "currency_unit": "owner_credit",
    "campaign_ceiling_microcredits": 10000000,
    "batch_ceiling_microcredits": 500000
  },
  "execution_window": {
    "start": "2027-01-02T00:00:00Z",
    "end": "2027-01-10T00:00:00Z"
  },
  "artifact_retrieval_procedure": "Owner downloads the original JSONL and manifest from Hyperagent unchanged and imports them locally."
}
```

Authorization validation rejects unknown fields and requires:

- nonblank `authorized_by`, `written_reference`, and
  `artifact_retrieval_procedure`;
- a timezone-aware `authorized_at` timestamp;
- unique authorized objectives and a positive `max_batch_size` in
  `1..=1000`;
- the direct `hyperagent` channel, provider, and harness with a roster
  `model_identity`, and a nonblank revision when one is present;
- a nonblank rights basis and review reference with a lowercase SHA-256
  `terms_sha256`;
- positive budget ceilings with the batch ceiling not above the campaign
  ceiling;
- a timezone-aware execution window whose end is after its start.

A structurally valid authorization can still leave preparation incomplete:
the plan reports `objective_not_authorized:<objective>` for any configured
objective the authorization omits, and
`batch_size_exceeds_authorization:<objective>` when an objective's
`batch_size` exceeds the authorized `max_batch_size`.

## Planning

```sh
cargo run -p euthymia-generate -- expanded-plan \
  --config path/to/owner-expanded-campaign.json \
  --authorization path/to/owner-authorization.json \
  --state-dir target/expanded-campaign-state
```

Omit `--authorization` to inspect the deterministic plan and its fail-closed
readiness reasons before authorization exists.

The command validates the inputs, writes `expanded-plan.json` into the state
directory atomically, and prints a one-line summary. Output is deterministic:
re-running with identical inputs leaves the existing plan unchanged, while
running with changed inputs against an existing `expanded-plan.json` fails
closed instead of overwriting it. Stateful commands hold the state directory
`.campaign.lock` for the whole operation, matching the single-lane campaign.

The plan contains:

- per-objective initial and mature targets, bounded batch counts, and stable
  batch IDs `<objective-slug>-batch-000001`, for example
  `single-turn-sft-batch-000001`;
- the calibration slice: objective, candidate count, first/last batch IDs,
  required measurements, and the fact that scaled batches are gated until the
  slice is measured;
- blocking gate status with recorded waivers, plus `open_gates`;
- authorization summary and SHA-256 digests of the canonical config and
  authorization;
- readiness: `preparation_complete`, `blocking_reasons`,
  `authorized_for_calibration_slice`, and
  `authorized_for_scaled_batches` (always `false` at plan time),
  with a machine-readable scaled-batch gate reason;
- telemetry requirements, monitored pause conditions, downstream gates, and
  out-of-scope activities.

## Calibration-first execution and reporting

The calibration slice is the first slice of the configured calibration lane
(informed by RM-2688). Issue and import that slice through the existing bounded
batch tooling, obtain independent admission measurements, and record them in the
measurements file. Scaled batches remain unauthorized until calibration is
marked measured and preparation is complete.

```sh
cargo run -p euthymia-generate -- expanded-report \
  --config path/to/owner-expanded-campaign.json \
  --authorization path/to/owner-authorization.json \
  --state-dir target/expanded-campaign-state \
  --measurements path/to/owner-measurements.json
```

The report is written to `expanded-report.json` in the state directory by
default, or to `--output <path>`. Like the plan, it is deterministic and
atomic; changed inputs against an existing output fail closed, so use a fresh
output or state directory for a new snapshot. Optional `--authorization` also
checks that the measurement currency unit matches the authorized budget unit.

## Measurements contract

```json
{
  "schema": "euthymia-expanded-campaign-measurements-v1",
  "currency_unit": "owner_credit",
  "measured_at": "2027-01-05T12:00:00Z",
  "calibration": {
    "objective": "single_turn_sft",
    "slice_candidates": 250,
    "exported": 250,
    "imported": 248,
    "schema_valid": 245,
    "rejected": 3,
    "quarantined": 0,
    "duplicates": 0,
    "admitted": 200,
    "usage": {
      "observed_microcredits": 125000,
      "unknown_usage_events": 0,
      "reserves_microcredits": 250000,
      "unreconciled_unknown_usage": false
    },
    "taxonomy_deficits": {},
    "semantic_diversity": {
      "metric": "unique_scenario_clusters",
      "value": "91",
      "evidence_reference": "owner calibration report"
    },
    "lineage_conflicts": 0,
    "failure_modes": [],
    "gaps": [],
    "measured": true,
    "measured_at": "2027-01-04T12:00:00Z"
  },
  "lanes": [
    {
      "objective": "single_turn_sft",
      "planned": 5000,
      "exported": 1000,
      "imported": 990,
      "schema_valid": 985,
      "rejected": 5,
      "quarantined": 0,
      "duplicates": 0,
      "admitted": 820,
      "usage": {
        "observed_microcredits": 500000,
        "unknown_usage_events": 0,
        "reserves_microcredits": 2500000,
        "unreconciled_unknown_usage": false
      },
      "taxonomy_deficits": {},
      "semantic_diversity": {
        "metric": "unique_scenario_clusters",
        "value": "91",
        "evidence_reference": "owner calibration report"
      },
      "lineage_conflicts": 0,
      "failure_modes": [],
      "gaps": [],
      "mature_target_justified": true
    }
  ]
}
```

Rules enforced before report generation:

- all four lanes appear exactly once and each `planned` value matches the
  configured initial target;
- `exported <= planned`, `imported <= exported`, `schema_valid <= imported`,
  and `admitted`, when present, is not above `imported`;
- calibration is for the configured objective and exact slice size, with
  internally consistent counts;
- taxonomy deficit entries are positive; failure modes, gaps, metrics, and
  evidence references are nonblank;
- any unknown usage event requires either an explicit unreconciled flag or a
  nonblank reconciliation reference. Unknown usage is never silently treated as
  zero;
- duplicate keys, unknown fields, and blank values fail closed;
- optional top-level `go_no_go` records the owner's decision with
  `decision` (`go` or `no_go`), `rationale`, `decided_by`, and a
  timezone-aware `decided_at`.

Missing evidence stays missing. `admitted` may be `null` (or a lane
omitted from admitted counts), `observed_microcredits` may be `null`, and
`semantic_diversity` or `mature_target_justified` may be `null`. The report
then emits `null` yields or costs and marks the corresponding go/no-go
evidence item `unknown` or `fail` rather than inventing values.

## Report contents and stop/restart policy

The report includes:

- per-lane rows and totals for planned/exported/imported/schema-valid/rejected/
  quarantined/duplicates rows, plus admission yield as `admitted / imported`
  only when both numbers exist, remaining initial-target rows, and rows pending
  downstream admission;
- calibration admission yield, measurement status, and whether scaled batches
  are now authorized;
- taxonomy deficit cells and rows; semantic diversity, lineage conflicts,
  failure modes, gaps, and mature-target justification as reported by the owner;
- usage reserves, known observed usage, unknown usage events, unreconciled
  unknown usage, and cost-per-imported / cost-per-admitted ratios only when
  every lane reports observed usage and no unknown usage events remain. Lane
  usage totals avoid double-counting the calibration slice, which must be
  included in its lane measurement;
- observed pause conditions (`unknown_usage_unreconciled`,
  `quarantined_rows_present`, `lineage_conflict_detected`,
  `taxonomy_deficit_present`, `mature_corpus_target_not_justified`, and
  `calibration_slice_unmeasured`);
- go/no-go evidence items with `pass`, `fail`, or `unknown` status for
  blocking gates, owner authorization, calibration measurement, usage
  observation and reconciliation, lineage conflicts, taxonomy deficits,
  admission yield availability, and mature-target justification, plus any
  owner-recorded decision.

Pause and restart:

- Do not issue scaled batches when the plan's preparation is incomplete, when
  calibration is not measured, when usage is unknown/unreconciled, when rights
  or provenance evidence is missing, or when duplicates, rejections, lineage
  conflicts, or quarantined rows rise beyond owner expectations.
- To restart after resolving a pause, update the reviewed config or
  authorization and measurements inputs as appropriate and write to a fresh
  state/output path when the deterministic artifact must change. Never edit
  checkpoints, artifacts, or previous plan/report files by hand.

## What remains owner-controlled

Live Hyperagent execution, exact model/revision selection, account/session
handling, original artifact downloads, written rights approval, provider
evidence capture, budget amounts and reconciliation evidence, independent
rubric/admission review (#17), DPO assembly (#18), held-out evaluation (#19),
final dedup/splits/assembly (#20), publication (#21), and the Agoge-Forger
manifest handoff (#26) remain owner responsibilities and downstream gates.
