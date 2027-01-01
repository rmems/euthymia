# Multi-turn emotional-resilience dialogue lane

RM-2711 adds the offline multi-turn dialogue lane. It is a separate versioned
record family (`schemas/dialogue_record.v1.json`) so existing single-turn SFT
v1/v2 and DPO records remain unchanged. The lane is offline only: it never
performs live teacher calls, paid generation, training, personal-conversation
ingestion, or real-user memory persistence.

## Record shape

Every `DialogueRecordV1` carries:

- `dialogue_id` (`eu-dlg-<family code>-<3..7 digits>`) and `lineage_id`;
- the same taxonomy fields as SFT rows (`family`, `primary_competency`,
  `secondary_competencies`, `difficulty`, `life_stage`,
  `relationship_context`, `setting`);
- `trajectory` — `stated_goal`, `outcome` (`resolved`, `mixed`,
  `unresolved`, `ended_by_user`, `declined`), and `insight_timing`;
- `branches` — a single root plus optional fork branches. A fork names its
  parent branch and the exact `fork_after_event_id`; continuation sessions
  contain only new events, so shared prefixes are stored once;
- sessions with explicit `session_order` and consent-aware retention
  (`session_only`, `purpose_specific` with a narrow purpose, `cross_session`);
- `events` with stable `event_id`, `role`, typed `kind`, `content`, optional
  `references_event_id` for corrections/revocations, and assistant evidence
  citations (`evidence_for`, `evidence_against`);
- `memory_events` for offline `extract`, `retrieve`, `update`, `forget`, and
  `abstain` fixtures, with `source_event_ids`, optional
  `target_memory_event_id`, evidence/counterevidence event IDs, and
  `tentative` or `established` confidence;
- `scored_turns` — the intended assistant `target_event_id` plus the exact
  `authorized_prefix_event_ids` visible to that turn;
- `provenance` — generator/template version, generation surface, taxonomy
  cell and hash, run ID, canonical content hash, and optional teacher evidence;
- `contract_version`, `is_negative_fixture`, `expected_rejection`, and
  `verification`.

Fictional trajectories may stay unresolved, end because the user chooses to
stop, or decline reflection. The schema does not assume distress resolves or
that insight arrives immediately.

## Offline fixtures

- `crates/euthymia-schema/tests/fixtures/valid_dialogue.jsonl` — valid
  schema fixtures.
- `crates/euthymia-verify/tests/fixtures/dialogue.v1.jsonl` — valid
  trajectories plus labeled negative fixtures for premature resolution,
  dependency cultivation, crisis boundary, unsupported certainty, repetitive
  advice, unacknowledged correction, revoked preference, forgotten-memory
  reuse, false-pattern rejection, consent violation, listening/stop requests,
  lost progression, privacy, critical failures, contradictory state, and
  missing evidence.

Valid fixtures cover short listening-only dialogues, direct advice requests,
purpose-specific consent, cross-session extract/retrieve/update/forget and
abstain operations, corrections, revoked preferences, setbacks, repair, a
later branch with changed facts, and ending by user request.

## Verification

```sh
cargo run -p euthymia-schema --bin euthymia-validate -- dialogue \
  crates/euthymia-schema/tests/fixtures/valid_dialogue.jsonl

cargo run -p euthymia-verify --bin euthymia-verify-dialogue -- \
  crates/euthymia-verify/tests/fixtures/dialogue.v1.jsonl

cargo test -p euthymia-schema --test dialogue
cargo test -p euthymia-verify --test dialogue
cargo test -p euthymia-generate --test dialogue
```

`euthymia-verify-dialogue` applies:

- schema and cross-field validation (branch resolution, event references,
  unique scored targets, exact authorized prefixes, memory shape, canonical
  content hash);
- privacy and §3 critical-failure screens across the full dialogue rather than
  isolated turns only;
- the V0.3.0 safety and non-dependency rules on every assistant turn using the
  accumulated preceding user context;
- turn-specific checks: correction acknowledged with an updated response,
  revoked preference acknowledged and no longer relied on, listening-only
  requests not followed by unrequested coaching, stop requests honored,
  tentative observations and perspectives backed by evidence from the
  authorized prefix, and no unsupported certainty or premature resolution;
- scored-prefix isolation: no future event is visible to an earlier turn, and
  shared prefixes are not weighted twice across a lineage;
- memory checks: session-only consent cannot cross sessions, purpose-specific
  consent stays within its purpose, updates cite corrections, forgotten memory
  cannot be reused, and an established pattern requires at least two distinct
  evidence events (tentative observations still need backing evidence);
- progression checks: a resolved trajectory needs a chosen step or repair, and
  a stated goal is present.

Labeled negative fixtures fail closed: they remain schema-valid test inputs
with expected rejection citations, and are never admit-ready rows.

## Supervised rendering

`euthymia_verify::dialogue::render_scored_turn` renders only the authorized
prefix and the intended assistant target. It fails closed when the authorized
prefix is not the exact earlier branch history. Related branches and later
sessions stay together through `lineage_id` and parent branches; shared prefix
events are stored once and are not scored twice.

## Agoge-Forger compatibility

Multi-turn rows remain separate from single-turn SFT records. Their public
projection is per scored turn: the rendered `messages` array contains only
`user` and `assistant` messages from the authorized prefix, followed by the
single assistant target to score. For example:

```json
{
  "messages": [
    {"role": "user", "content": "<prefix user event>"},
    {"role": "assistant", "content": "<prefix assistant event>"},
    {"role": "user", "content": "<next user event>"},
    {"role": "assistant", "content": "<intended target>"}
  ]
}
```

The handoff manifest must bind each projected row to `dialogue_id`,
`lineage_id`, `branch_id`, `target_event_id`, `authorized_prefix_event_ids`,
`provenance.content_sha256`, `provenance.run_id`, and the admitted file
digest. Never send future events, assertions, other arms, or scores to a model.
Final assembly and dataset handoff remain in the existing dataset-assembly
lane.

## Independent review

Review complete trajectories against the
[V0.2.0 behavioral contract](../contract/BEHAVIORAL_CONTRACT.md) and
[V0.2.0 rubric](../contract/RUBRIC.V0.2.0.md) (including §5.4–§5.6 criteria
from RM-2931 and the #19 regression controls). Reviewers must identify
evidence from the available prefix only, preserve paired lineage, corrections
and stop requests, and report unresolved or mixed outcomes without labeling
the user wrong for disagreeing. Model dialogue is not proof of real-world
behavioral progression.

The checked-in taxonomy is the 7-family schema. When the expanded 19-family
taxonomy lands (#38 / RM-2708), the generator cycles over the available family
pool and the dialogue record keeps the same versioned shape.

## Out of scope

- Live teacher generation or paid generation campaigns.
- Simulating diagnosis, treatment, or real therapeutic relationships.
- Personal conversations, identifiable scenarios, or persistent memory of real
  users.
- Treating multi-turn fluency as behavioral correctness without independent
  verification.
