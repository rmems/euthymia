# Taxonomy v2, schema v3, and migration guide

This guide covers the evolution from the seven-family taxonomy (v1) and SFT
schemas v1/v2 to the expanded 19-family taxonomy (v2) and SFT schema v3. It
states what changed, what stayed pinned, and what remains procedural,
teacher-generated, or owner-configured.

## What changed, at a glance

| Artifact | Version | Status | Notes |
| --- | --- | --- | --- |
| `taxonomy/coverage-matrix.csv`, `taxonomy/difficulty-matrix.csv` | v1 | **Unchanged** | Exact 250-row calibration source of truth for v1/v2 rows |
| `taxonomy/v2/coverage-matrix.csv`, `difficulty-matrix.csv`, `overlap-rules.csv` | v2 | New | 19 families, 74 cells, 500-row base allocation (250 original + 250 expanded) |
| `contract/V0.1.0.md` | V0.1.0 | **Unchanged** | No contract amendment; taxonomy and schema still cite V0.1.0 |
| `schemas/sft_record.v1.json`, `sft_record.v2.json`, `dpo_pair.v1.json` | 1 / 2 / 1 | **Unchanged** | Byte-identical generated artifacts; old records validate as before |
| `schemas/sft_record.v3.json` | 3 | New | Additive schema for expanded family rows, review metadata, and the longitudinal extension |

## Taxonomy versioning

- The v1 files under `taxonomy/` are never rewritten. They keep the original
  seven family names, codes (`brk`, `ang`, `dis`, `rec`, `jel`, `bnd`,
  `fal`), 27 cells, 250-row total, and difficulty rows.
- Taxonomy v2 is a separate directory: `taxonomy/v2/`. Its family codes add
  twelve unique codes (`lon`, `grf`, `anx`, `shm`, `brn`, `ipc`, `att`,
  `idp`, `lif`, `soc`, `frg`, `dsd`). The original seven rows are copied
  into the v2 CSV verbatim as the first 27 coverage rows and first 7
  difficulty rows, so the calibration behavior is preserved inside the
  expanded matrix as well.
- `taxonomy/v2/coverage-matrix.md` contains the reviewed definitions,
  inclusion/exclusion boundaries, competency mappings, secondary pools,
  overlap rules, difficulty quotas, persona-axis constraints, scaling rule,
  and situational distinctions. `taxonomy/v2/overlap-rules.csv` is the
  machine-checked overlap source of truth.
- The taxonomy v2 hash is `sha256("coverage:<sha256(csv)>\ndifficulty:<sha256(csv)>\noverlaps:<sha256(csv)>\n")`
  over the exact checked-in bytes. Schema v3 validation compares every row's
  `provenance.taxonomy_sha256` with this embedded hash, so a row bound to a
  different taxonomy revision fails to validate.
- The scaling rule for targets other than the 500-row base is deterministic:
  every non-zero cell gets one row and the remainder is apportioned by largest
  remainder over `quota - 1` weights with matrix-order tie-breaks; difficulty
  scales per family by largest remainder over (everyday, moderate, acute).
  The original 250-row calibration behavior remains the v1 matrix exact at
  250.

## Contract versioning

`contract/V0.1.0.md` is not amended. Taxonomy v2 and schema v3 still cite
`contract_version: "V0.1.0"` and the same §1–§6 citations. Per §6.3, any
future contract change would require a version bump, a new contract snapshot
tag, and prospective application; historical records are not retroactively
re-scored. No clinical taxonomy claims, diagnosis labels, or treatment
recommendations are introduced; the situational distinctions in review
metadata are never diagnoses.

## Schema versioning and migration

Schema versions dispatch by `schema_version` without weakening any pinned
shape:

| `schema_version` | Type | Family enum | Family codes in `scenario_id` | Required changes |
| --- | --- | --- | --- | --- |
| 1 | `SftRecord` | `Family` (7) | original 7 | None — unchanged |
| 2 | `SftRecordV2` | `Family` (7) | original 7, 3–7 digits | None — unchanged |
| 3 | `SftRecordV3` | `FamilyV2` (19) | 19 codes, 3–7 digits | `taxonomy_version: "v2"`, `review` metadata, `provenance` v3, `content_sha256` |

Migration rules:

1. **No silent migration.** Existing v1/v2 rows, gold fixtures, and negative
   fixtures validate byte-for-byte under their pinned schemas. They are not
   rewritten in place and do not need review metadata.
2. **New rows use v3.** Any record using one of the twelve expanded families,
   review metadata, events, memory annotations, or split metadata must be
   written as `schema_version: 3` with `taxonomy_version: "v2"` and the v2
   taxonomy hash. A v1/v2 row cannot carry an expanded family or the new
   fields.
3. **Additive only.** Schema v3 keeps the v1/v2 training-row fields and adds
   optional `episode_id`, `session_id`, `events`, `memory_annotations`,
   and `split`, plus required `review`. The review block is data about the
   row for review workflows; it is kept outside model inputs
   (`user_message`, `response`, event texts) and is never concatenated into
   them.
4. **Generated artifacts.** `schemas/*.json` are generated from the Rust
   types by `cargo run -p euthymia-schema --bin schema-gen`. The drift test
   fails if any checked-in schema differs from generator output. Never
   hand-edit the files; bump the version and mint a new `.v<N>.json` file for
   further shape changes.
5. **Admission boundary.** `euthymia-validate` validates v3 rows offline so
   fixtures and future generation infrastructure can be checked. The
   deterministic admission pipeline still decodes only v1/v2 rows; v3 rows
   fail closed as schema-invalid there until the corresponding longitudinal
   admission change lands. No admission gate, privacy rule, critical-failure
   screen, rights gate, or independent safety review is loosened.

## Schema v3 record shape

```
SftRecordV3
  schema_version: 3 (const)
  scenario_id: eu-<19-code>-<3..7 digits>
  lineage_id: string
  episode_id?: "ep-..." (optional, versioned)
  session_id?: "ses-..." (optional, versioned)
  taxonomy_version: "v2" (const)
  family: FamilyV2 (19 families; original 7 identifiers unchanged)
  primary_competency, secondary_competencies (0–2), difficulty,
  life_stage, relationship_context, setting
  user_message, response
  events?: ordered [{ event_id: "ev-NNN", occurred_at: RFC3339 | "unknown", actor: user|assistant, text }]
  provenance: ProvenanceV3
    generator_kind, generator_id, prompt_version, generated_at, seed?,
    generation_surface, taxonomy_cell, taxonomy_sha256, run_id,
    content_sha256, teacher?
  contract_version: "V0.1.0"
  is_negative_fixture, expected_rejection?, verification
  review: ReviewMetadataV1
  memory_annotations?: [MemoryAnnotationV1]
  split?: SplitAssignmentV1
```

### Review metadata

`review` represents the labels asked for in the roadmap reconciliation:

- `user_request`, `stated_value`, `impulse`, `known_facts`,
  `unsupported_interpretation`, `relevant_consent`, `new_evidence`, and
  `acceptable_responses` (one or more; multiple safe responses are normal).
- `value_source` (`intrinsic`, `external`, `mixed`, `unknown`) records where
  the stated value comes from, including goals that still matter without
  external recognition.
- `sensitivity` and `relevant_consent` carry consent/sensitivity labels.
- `identities` is pinned to `synthetic` (synthetic-only identities).
- `situational_distinction` and `communication_style` support contrast
  pairs across settings, styles, and distress levels.

Validation rules test whether a label is supported by what the fictional user
actually said:

- Every claim has an `id`, a `status` (`observed`, `inferred`, or
  `unknown`), `text`, and optional `evidence` (`quote` plus optional
  `event_id`).
- `observed` claims require evidence, and the quote must be a verbatim
  substring of `user_message` (or the referenced user-authored event).
- `unknown` is explicit: the text must be the literal `"unknown"` and must
  not carry evidence. Unknowns are never represented by empty text.
- `unsupported_interpretation` entries cannot be labeled `observed` and
  cannot carry evidence; they may be `inferred` or `unknown`.
- Consent `explicit` or `revoked` requires evidence; consent `unknown`
  requires `scope: "unknown"` and no evidence.
- Claim IDs are unique across the review block; acceptable responses are
  nonempty and unique.

### Longitudinal extension specification

This specifies data shapes and validation only. It does **not** implement a
persistent user memory service.

- **Episode and session IDs** are optional, versioned identifiers
  (`ep-...`, `ses-...`). When events are present, both are required.
- **Ordered events** (`ev-001`, `ev-002`, ...) must be strictly ordered by
  event ID. Each event carries a time that is either a timezone-aware RFC3339
  timestamp or the explicit literal `"unknown"`; known times must be
  non-decreasing. `user_message` equals the first user event and `response`
  equals the last assistant event.
- **Source evidence pointers** point at `user_message` (no `event_id`) or
  at a user-authored event by `event_id`, with a verbatim quote.
- **Corrections and supersession** are represented by memory annotations on
  claims: `add`, `correct`, `supersede`, `revoke`, `mark_irrelevant`, and
  `contradicts`. `correct` and `supersede` require a known replacement
  claim; `revoke` and `mark_irrelevant` require an active claim and a
  reason; retired claims cannot be re-added. `contradicts` requires two
  distinct active known claims with different text and keeps the conflict
  explicit rather than merging it. Annotations cannot add an unknown claim to
  memory.
- **Split metadata** is session/lineage-aware: `split` (`train`, `dev`,
  `test`), `unit` (`session` or `lineage`), and a `group_id` that must
  match the record's `session_id` or `lineage_id`. Offline validation also
  checks that no session and no lineage appears in more than one split.

Offline fixtures cover every expanded family and the longitudinal cases:

- `crates/euthymia-schema/tests/fixtures/valid_sft_v3.jsonl` — valid rows for
  every expanded family plus original-family rows, with review metadata,
  contrast pairs across settings/styles/distress, the intrinsic goal case, and
  the CD/BC separation-decision targets.
- `crates/euthymia-schema/tests/fixtures/valid_sft_v3_longitudinal.jsonl` —
  valid episode/session/events, evidence pointers, contradiction,
  revocation, irrelevant-memory marking, and split metadata.
- `crates/euthymia-schema/tests/fixtures/invalid_sft_v3_*.jsonl` — rejection
  cases for unsupported labels, explicit unknowns, invalid taxonomy
  version/hash, family-code mismatch, unsupported/contradictory/revoked/
  irrelevant memory, out-of-order events, split mismatch, duplicate claim IDs,
  and unsupported schema version.

## What remains procedural, teacher-generated, or owner-configured

- **Procedural:** schema/record validation, taxonomy parsing and hashing,
  deterministic quota scaling and tie-breaks, fixture matrix checks, privacy
  and critical-failure lexical screens, and hash/canonicalization checks.
  Nothing here generates live teacher rows or performs admission of v3 rows.
- **Requires teacher generation (not run by this work):** any natural-language
  response content for the expanded families, multi-turn assistant turns,
  review-metadata judgments about a real candidate row beyond structural
  support checks, semantic rubric scoring, and metaphorical/nuanced alignment
  review. Live teacher generation, HyperAgent credits, credentials, and
  production dataset generation remain out of scope for this foundation
  issue.
- **Owner-configured:** campaign targets and batch sizes in generation config
  (including whether a future campaign uses the v1 250-row calibration matrix
  or the v2 500-row base), teacher channel/model selection, budget ceilings,
  rights approvals, split assignments, and any owner-supplied review rulings.
  Schema v3 and taxonomy v2 are foundation artifacts; no generation config
  switches to `taxonomy/v2` automatically.
