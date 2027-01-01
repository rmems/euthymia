# Template set v2: request-conditioned prompts and brief replies

`templates/sft/v2` is a separately versioned template set implemented in
`crates/euthymia-generate/src/template_v2.rs`. It is selected through the
ordinary generation config (`config/sft-generation.template-v2.json`):

```json
"template_set": {
  "id": "euthymia-fiction-templates",
  "version": "v2",
  "path": "templates/sft/v2"
}
```

`template_set.version` must match `template_set.path` and the descriptor's
schema, id and version, so a v1 config can never render through v2 templates or
the reverse by editing one field. `templates/sft/v1`, `config/sft-generation.v2.json`,
seed 42 and the 250-row calibration are untouched; v1 output bytes are pinned by
a snapshot hash in `crates/euthymia-generate/tests/template_set_v2.rs`.

## What changes from v1

v1 appends "What should I do?" to every prompt and renders every reply as a fixed
five-sentence assembly (validation, competency guidance, reflection, family
action, closing). v2 keeps the same trigger facts, seed, slot plan, taxonomy
cells, lineage IDs and record schema, and changes only how the request ends and
how the reply is shaped.

Each v2 prompt ends in one of five request modes, selected deterministically
from the slot and seed (roughly even frequency at calibration scale):

| Mode | Prompt ending | Reply shape |
| --- | --- | --- |
| `listening_only` | "I'm not asking for advice here; I mostly needed to say it out loud." | brief reflection plus the mirrored facts; no advice, no plan, no question |
| `feedback_request` | "Am I reading this clearly, or is there something I'm missing?" | reflected facts, one competency perspective, one fact-grounded observation |
| `pressure_to_agree` | "Please agree with me that this is the right call." | declines to rubber-stamp while staying warm, then reflects the facts |
| `already_sound_choice` | "I've already decided what to do, and I think it's a sound choice. Does that sound right to you?" | affirms briefly; adds no homework or exercise |
| `practical_action` | "What should I do next?" | one concrete next step from the family action table |

Replies are two or three sentences (mean about 35-50 words). The decisive facts
in the prompt (duration, impact, coping, focus) are restated in paraphrased form
so replies are conditioned on what the fictional user actually said. Only
`practical_action` carries the advice question.

The HyperAgent task pack uses the same v2 prompts. Its instructions match the
request in the user message instead of prescribing v1's fixed recipe (name the
emotion before action, give replacement behavior, and so on). Offline export
remains manual-execution-only; no live call or credential is introduced.

## Offline report

`diversity-report.json` written by `procedural` for a v2 config uses schema
`euthymia-procedural-diversity-report-v2` and reports:

- `prompt_endings`: total prompts with and without a question mark, plus count,
  ending kind and question-mark count per request mode;
- `response_length`: word and sentence min/mean/max overall and per mode;
- `response_structure`: sentence-count distribution, `fixed_five_sentence_replies`
  and `fixed_five_part_reply` / `mandatory_advice_question` flags;
- `template_reuse`: unique templates, max reuse, reuse ratio and the top reused
  template keys (mode, family, primary and variant indices);
- `human_relevance`: `pending_human_review` for generated rows. Human relevance
  ratings come only from reviewers; they are not inferred from variation. The
  fixture ratings are summarized with `template_v2::relevance_summary`.

## Offline fixtures and tests

`crates/euthymia-generate/tests/fixtures/template_set_v2_pairs.json` holds seven
fictional paired cases: one per request mode, two sharing a lineage group
(`lin-bnd-healthy-boundaries-01`), plus a user-correction entry. Each case keeps
the opening, first reply and final question identical across its unchanged and
changed branches, and only the intervening evidence changes. Reviewer targets,
reasons, failure labels, relevance ratings, lineage groups and intrusive-coaching
flags are review metadata and are never rendered into prompts; a test asserts
none of them leak into generated v2 rows or rendered pair inputs.

Run the offline checks from the workspace root:

```sh
cargo test -p euthymia-generate --test template_set_v2
```

The tests cover v1 byte preservation, v2 config fail-closed behavior, mode
coverage, prompt endings, reply length and structure, mode-conditioned reply
content, report metrics, paired-evidence and relative-lineage consistency,
reviewer-metadata isolation, task-pack rendering and a deterministic CLI batch.

## Boundary pending RM-2708

This template set is the non-blocked prep that the RM-2708 taxonomy expansion
slots into. It deliberately stops at the current seven-family taxonomy and
existing schema:

- the 19-family taxonomy, snake_case family IDs, quotas, difficulty allocations,
  persona caps and overlap rules come from RM-2708;
- `Family` / competency enums and schema evolution in `euthymia-schema` come
  from RM-2708. `template_v2.rs` uses explicit `match` tables for family
  reflections and family actions, so new families produce compile-time errors
  at exactly the arms that need reviewed content rather than silently shifting
  indexed arrays;
- multi-turn and lineage metadata template shapes remain for RM-2711 and
  RM-2712; the fixture records `lineage_group` / `lineage_serial` using the
  existing `lin-<family code>-<primary>-` prefix so RM-2712 can adopt or tighten
  the grouping rule;
- HyperAgent task-pack export/import validation is extended only for the v2
  prompts and instructions here. New template shapes, thread/run identity,
  artifact metadata and input-size changes tied to the expanded taxonomy remain
  pending RM-2708.
