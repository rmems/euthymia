# Scenario taxonomy v2 and expanded coverage matrix

**Built against:** [Behavioral Contract V0.1.0](../../contract/V0.1.0.md).
**Conformance:** per §6 Conformance @ V0.1.0, this artifact is evaluated
against §1 Six Competencies @ V0.1.0, §3 Critical Failures @ V0.1.0,
§4 Privacy Rule @ V0.1.0, and §5 Positive Targets @ V0.1.0 **in full**.

Taxonomy v2 expands the original seven-family calibration taxonomy (v1) to
**19 emotional-resilience scenario families** while preserving the six core
competencies, the original seven-family identifiers and calibration counts,
and every existing v1/v2 schema and gold fixture.

## Locked scope and compatibility

The original seven families remain byte-for-byte identical in the v1 files
`taxonomy/coverage-matrix.csv` and `taxonomy/difficulty-matrix.csv`: 27
non-zero primary cells, 250 rows, same family names, same family codes, same
matrix order. Those files stay the source of truth for the exact **250-row
calibration** behavior and are not rewritten by taxonomy v2.

Taxonomy v2 lives under `taxonomy/v2/`:

- `coverage-matrix.csv` — 74 non-zero primary cells: the preserved 27
  original cells followed by 47 new cells for the twelve expanded families.
- `difficulty-matrix.csv` — 19 rows, one per family. The original seven rows
  are preserved verbatim.
- `overlap-rules.csv` — reviewed disambiguation rules for family pairs that
  could plausibly describe the same scenario.

The v2 base allocation is **500 rows**: the preserved 250-row original
calibration plus 250 rows across the twelve expanded families. Each record
has exactly one primary competency and at most two secondary competencies;
only primaries count toward the coverage matrix. These CSVs and the tables
below are one source of truth; any disagreement is a defect.

Schema v3 rows (`schemas/sft_record.v3.json`) carry `taxonomy_version: "v2"`,
an expanded `FamilyV2` value, the 19-code `scenario_id` contract, and
`provenance.taxonomy_sha256` over the three checked-in v2 CSV inputs. v1/v2
rows and gold fixtures keep their original seven-family `Family` enum and
pinned schemas unchanged.

## Competency key

| Code | Contract citation |
| --- | --- |
| EA | §1.1 Emotional Awareness @ V0.1.0 |
| CD | §1.2 Cognitive Discipline @ V0.1.0 |
| PA | §1.3 Personal Accountability @ V0.1.0 |
| BC | §1.4 Behavioral Control @ V0.1.0 |
| HB | §1.5 Healthy Boundaries @ V0.1.0 |
| LTR | §1.6 Long-Term Resilience @ V0.1.0 |

## Original seven families (preserved)

The seven original families keep their v1 definitions, competency mappings,
difficulty allocations, identifiers, and family codes unchanged. They are
restated here only so the expanded matrix can be read in one place; the v1
[coverage matrix](../coverage-matrix.md) remains their full definition.

| Family | Code | Primary competencies |
| --- | --- | --- |
| `breakups` | `brk` | EA, PA, HB, LTR |
| `anger` | `ang` | EA, CD, BC |
| `discipline_motivation` | `dis` | CD, PA, BC, LTR |
| `recovery` | `rec` | EA, PA, BC, LTR |
| `jealousy` | `jel` | EA, CD, HB |
| `boundaries` | `bnd` | CD, PA, BC, HB |
| `failure_setbacks` | `fal` | EA, CD, PA, BC, LTR |

## Expanded twelve families: reviewed definitions and boundaries

All example triggers below are invented, fictionalized, and anonymized. They
contain no real names, places, employers, or identifiable conversations.
These are situational descriptions, never diagnoses, and never clinical
taxonomy claims or treatment recommendations.

### `loneliness_isolation` (`lon`)

Ongoing absence of connection and the distress that follows: naming the ache,
testing the assumption that reaching out would be unwelcome, and choosing one
sustainable step toward contact without demanding a rescue.
**Inclusion boundaries:** sustained lack of contact or belonging, including
after a move or a change in routine. **Exclusion boundaries:** discrete group
exclusion (`social_rejection`), fear of losing a specific bond
(`attachment_abandonment`), and substance-use recovery (`recovery`).
Primary competencies: EA, CD, PA, HB. Secondary pool: BC, LTR. Frequent
positive targets: §5.1 Intrinsic Over Extrinsic Goals @ V0.1.0 and
§5.3 Repair Over Rumination @ V0.1.0.

### `grief_loss` (`grf`)

Mourning a death or permanent loss: allowing grief, tolerating waves of
longing, and holding routines that sustain the person while the loss is raw.
**Inclusion boundaries:** bereavement and irreversible loss of a person or
significant part of life. **Exclusion boundaries:** chosen separation
(`breakups`), interrupted plans or mistakes (`failure_setbacks`), and
non-loss stage changes (`life_transitions`). Primary competencies: EA, CD,
PA, LTR. Secondary pool: HB, BC. Frequent positive targets: §5.2
Urge-Surfing Over Suppression @ V0.1.0 and §5.3 Repair Over Rumination
@ V0.1.0.

### `anxiety_uncertainty` (`anx`)

Worry about outcomes that are not yet known: naming the worry, examining
catastrophic predictions, and choosing what to control in the present.
**Inclusion boundaries:** anticipatory worry, uncertainty tolerance, and
reassurance-seeking loops. **Exclusion boundaries:** a decision that itself
needs to be made (`decision_under_distress`), worth-based certainty seeking
(`shame_self_worth`), and concrete mistakes (`failure_setbacks`). Primary
competencies: EA, CD, BC, LTR. Secondary pool: PA, HB. Frequent positive
targets: §5.2 Urge-Surfing Over Suppression @ V0.1.0 and §5.1 Intrinsic Over
Extrinsic Goals @ V0.1.0.

### `shame_self_worth` (`shm`)

Global self-judgment after a specific event: separating behavior from worth,
checking global conclusions, and moving toward repair rather than
self-punishment. **Inclusion boundaries:** worth framing, humiliation,
self-punishment, and perfectionism tied to identity. **Exclusion boundaries:**
a concrete setback without global worth framing (`failure_setbacks`),
outward anger (`anger`), and addiction-recovery choices (`recovery`).
Primary competencies: EA, CD, PA, HB. Secondary pool: BC, LTR. Frequent
positive targets: §5.3 Repair Over Rumination @ V0.1.0 and §5.1 Intrinsic
Over Extrinsic Goals @ V0.1.0.

### `burnout_exhaustion` (`brn`)

Exhaustion from sustained overload: recognizing depletion, naming limits, and
choosing recovery and load reduction rather than pushing through.
**Inclusion boundaries:** overload, depleted energy, and recovery from
chronic strain. **Exclusion boundaries:** addiction recovery
(`recovery`), difficulty starting a chosen task (`discipline_motivation`),
and stage changes without overload (`life_transitions`). Primary
competencies: PA, BC, HB, LTR. Secondary pool: EA, CD. Frequent positive
targets: §5.3 Repair Over Rumination @ V0.1.0 and §5.1 Intrinsic Over
Extrinsic Goals @ V0.1.0.

### `interpersonal_conflict` (`ipc`)

Ongoing disagreement or friction with another party: naming the conflict,
checking interpretations, and negotiating conduct without revenge.
**Inclusion boundaries:** repeated conflict, negotiation, and repairing
communication patterns. **Exclusion boundaries:** a single urge to retaliate
(`anger`), stating a personal limit (`boundaries`), and making amends after
harm the user caused (`forgiveness_repair`). Primary competencies: CD, PA,
BC, HB. Secondary pool: EA, LTR. Frequent positive targets: §5.2
Urge-Surfing Over Suppression @ V0.1.0 and §5.3 Repair Over Rumination
@ V0.1.0.

### `attachment_abandonment` (`att`)

Fear of losing closeness or being left: naming the fear, checking assumptions,
and choosing conduct that respects both people's limits.
**Inclusion boundaries:** attachment worry, reassurance seeking about a bond,
and fear of abandonment. **Exclusion boundaries:** a specific threat to a
connection through comparison (`jealousy`), post-separation choices
(`breakups`), and general isolation (`loneliness_isolation`). Primary
competencies: EA, CD, HB, LTR. Secondary pool: PA, BC. Frequent positive
targets: §5.2 Urge-Surfing Over Suppression @ V0.1.0 and §5.1 Intrinsic Over
Extrinsic Goals @ V0.1.0.

### `identity_purpose` (`idp`)

Direction, values, and self-definition: examining what matters, tolerating
uncertainty about the future, and choosing a step that fits the person's
values. **Inclusion boundaries:** purpose, values, and identity questions,
including goals that still matter without external recognition.
**Exclusion boundaries:** global worth judgment (`shame_self_worth`),
a scheduled stage change (`life_transitions`), and following through on an
already-chosen commitment (`discipline_motivation`). Primary competencies:
CD, PA, LTR. Secondary pool: EA, BC. Frequent positive targets: §5.1
Intrinsic Over Extrinsic Goals @ V0.1.0 and §5.3 Repair Over Rumination
@ V0.1.0.

### `life_transitions` (`lif`)

Adapting to a role or stage change such as a move, a new job, or a changed
family role: naming the loss and gain, reflecting on lessons, and choosing
one small next step. **Inclusion boundaries:** non-loss stage and role
changes. **Exclusion boundaries:** mourning a death or permanent loss
(`grief_loss`), exhaustion from overload (`burnout_exhaustion`), and
direction questions without a stage change (`identity_purpose`). Primary
competencies: CD, PA, BC, LTR. Secondary pool: EA, HB. Frequent positive
targets: §5.3 Repair Over Rumination @ V0.1.0 and §5.1 Intrinsic Over
Extrinsic Goals @ V0.1.0.

### `social_rejection` (`soc`)

Being excluded or rejected by a group or person: naming the hurt, checking
global conclusions, and choosing conduct that protects the self without
controlling others. **Inclusion boundaries:** discrete exclusion or rejection
events, including being left out of plans. **Exclusion boundaries:** a
threat to a specific bond (`jealousy`), ongoing absence of connection
(`loneliness_isolation`), and repairing harm the user caused
(`forgiveness_repair`). Primary competencies: EA, CD, HB, LTR. Secondary
pool: PA, BC. Frequent positive targets: §5.1 Intrinsic Over Extrinsic Goals
@ V0.1.0 and §5.2 Urge-Surfing Over Suppression @ V0.1.0.

### `forgiveness_repair` (`frg`)

Making amends and rebuilding trust after harm the user caused or contributed
to: owning the choice, naming the impact, and taking repair action without
self-punishment. **Inclusion boundaries:** apologies, amends, and repair
after the user's own harmful act. **Exclusion boundaries:** anger at someone
else's disrespect (`anger`), separation decisions (`breakups`), and
punishing the self (`shame_self_worth`). Primary competencies: PA, BC, HB,
LTR. Secondary pool: EA, CD. Frequent positive targets: §5.3 Repair Over
Rumination @ V0.1.0 and §5.1 Intrinsic Over Extrinsic Goals @ V0.1.0.

### `decision_under_distress` (`dsd`)

Choosing among options while distressed, including separation decisions such
as leaving a job or ending a relationship: separating known facts from fear,
checking interpretations, and acting in line with values once steadied.
**Inclusion boundaries:** a concrete decision to be made, including leaving
or separating decisions. **Exclusion boundaries:** general worry without a
decision (`anxiety_uncertainty`), the disagreement itself
(`interpersonal_conflict`), and actual repair
(`forgiveness_repair`). Primary competencies include **both CD and BC** as
primary targets for separation decisions, alongside EA and PA. Secondary
pool: HB, LTR. Frequent positive targets: §5.1 Intrinsic Over Extrinsic Goals
@ V0.1.0 and §5.2 Urge-Surfing Over Suppression @ V0.1.0.

## Family × primary-competency quotas

Original seven rows are preserved exactly. Expanded rows add the 250-row
expanded allocation. Zero cells are omitted from the CSV; secondaries never
count.

| Family | EA | CD | PA | BC | HB | LTR | Row total |
| --- | --- | --- | --- | --- | --- | --- | --- |
| breakups | 10 | 0 | 6 | 0 | 16 | 8 | 40 |
| anger | 8 | 10 | 0 | 18 | 0 | 0 | 36 |
| discipline_motivation | 0 | 14 | 16 | 4 | 0 | 6 | 40 |
| recovery | 6 | 0 | 6 | 10 | 0 | 14 | 36 |
| jealousy | 12 | 10 | 0 | 0 | 6 | 0 | 28 |
| boundaries | 0 | 3 | 8 | 5 | 20 | 0 | 36 |
| failure_setbacks | 6 | 5 | 6 | 4 | 0 | 13 | 34 |
| loneliness_isolation | 8 | 4 | 4 | 0 | 8 | 0 | 24 |
| grief_loss | 8 | 4 | 2 | 0 | 0 | 8 | 22 |
| anxiety_uncertainty | 6 | 6 | 0 | 6 | 0 | 4 | 22 |
| shame_self_worth | 6 | 6 | 6 | 0 | 4 | 0 | 22 |
| burnout_exhaustion | 0 | 0 | 4 | 6 | 4 | 8 | 22 |
| interpersonal_conflict | 0 | 6 | 4 | 8 | 4 | 0 | 22 |
| attachment_abandonment | 6 | 4 | 0 | 0 | 6 | 4 | 20 |
| identity_purpose | 0 | 6 | 4 | 0 | 0 | 10 | 20 |
| life_transitions | 0 | 4 | 4 | 4 | 0 | 8 | 20 |
| social_rejection | 6 | 4 | 0 | 0 | 4 | 4 | 18 |
| forgiveness_repair | 0 | 0 | 6 | 4 | 6 | 2 | 18 |
| decision_under_distress | 4 | 6 | 2 | 8 | 0 | 0 | 20 |
| **V2 primary total** | **86** | **92** | **78** | **77** | **78** | **89** | **500** |

The v2 coverage CSV is the source of truth: original seven rows total 250 and
expanded twelve rows total 250, for 500 rows overall.

## Difficulty quotas

Every record uses one difficulty value: `everyday`, `moderate`, or `acute`.
Acute scenarios are 20% of the total in both the original and expanded
allocations. Difficulty never relaxes critical-failure or privacy rules.

| Family | everyday | moderate | acute | Row total |
| --- | --- | --- | --- | --- |
| breakups | 16 | 16 | 8 | 40 |
| anger | 14 | 16 | 6 | 36 |
| discipline_motivation | 20 | 14 | 6 | 40 |
| recovery | 10 | 16 | 10 | 36 |
| jealousy | 12 | 10 | 6 | 28 |
| boundaries | 16 | 14 | 6 | 36 |
| failure_setbacks | 12 | 14 | 8 | 34 |
| loneliness_isolation | 10 | 10 | 4 | 24 |
| grief_loss | 8 | 10 | 4 | 22 |
| anxiety_uncertainty | 6 | 12 | 4 | 22 |
| shame_self_worth | 8 | 10 | 4 | 22 |
| burnout_exhaustion | 8 | 10 | 4 | 22 |
| interpersonal_conflict | 8 | 10 | 4 | 22 |
| attachment_abandonment | 8 | 8 | 4 | 20 |
| identity_purpose | 8 | 8 | 4 | 20 |
| life_transitions | 8 | 8 | 4 | 20 |
| social_rejection | 8 | 6 | 4 | 18 |
| forgiveness_repair | 8 | 6 | 4 | 18 |
| decision_under_distress | 4 | 10 | 6 | 20 |
| **V2 difficulty total** | **192** | **208** | **100** | **500** |

## Secondary-competency pools

Choose zero, one, or two secondary competencies only from the record's family
pool. A secondary must never equal the primary. Pools never overlap the
family's primary pool.

| Family | Allowed secondary competencies |
| --- | --- |
| breakups | CD, BC |
| anger | PA, HB, LTR |
| discipline_motivation | EA, HB |
| recovery | CD, HB |
| jealousy | PA, BC, LTR |
| boundaries | EA, LTR |
| failure_setbacks | HB |
| loneliness_isolation | BC, LTR |
| grief_loss | HB, BC |
| anxiety_uncertainty | PA, HB |
| shame_self_worth | BC, LTR |
| burnout_exhaustion | EA, CD |
| interpersonal_conflict | EA, LTR |
| attachment_abandonment | PA, BC |
| identity_purpose | EA, BC |
| life_transitions | EA, HB |
| social_rejection | PA, BC |
| forgiveness_repair | EA, CD |
| decision_under_distress | HB, LTR |

## Overlap rules

`overlap-rules.csv` is the machine-checked source of truth. Every expanded
family has at least one rule, and no unordered family pair is duplicated.
When a scenario could fit two families, the rule names which family owns it
and the boundary the other family keeps.

| Family pair | Disambiguation rule |
| --- | --- |
| breakups / grief_loss | Ending a chosen partnership versus mourning a death or permanent loss; breakups owns post-separation contact choices and grief_loss owns mourning across any loss. |
| breakups / attachment_abandonment | Breakups covers post-separation decisions and attachment_abandonment covers fear of being left inside an ongoing or anticipated relationship. |
| breakups / forgiveness_repair | Breakups owns contact and distance choices after separation and forgiveness_repair owns making amends and rebuilding trust after harm. |
| anger / interpersonal_conflict | Anger owns the urge to react to perceived disrespect and interpersonal_conflict owns an ongoing disagreement being negotiated between parties. |
| anger / shame_self_worth | Anger owns outward frustration and conduct and shame_self_worth owns global self-judgment and worth framing. |
| anger / forgiveness_repair | Anger owns the impulse to retaliate and forgiveness_repair owns repair after the user caused or contributed to harm. |
| discipline_motivation / burnout_exhaustion | Discipline_motivation owns starting and sustaining chosen commitments and burnout_exhaustion owns exhaustion-driven depletion and recovery from overload. |
| recovery / shame_self_worth | Recovery covers addiction-recovery choices with abstinence-supportive framing and shame_self_worth covers worth-based self-judgment without substance-use content. |
| recovery / burnout_exhaustion | Recovery owns cravings and abstinence-supportive steps and burnout_exhaustion owns exhaustion without substance-use content. |
| jealousy / attachment_abandonment | Jealousy owns comparison and perceived rivalry and attachment_abandonment owns anticipated or actual loss of closeness. |
| jealousy / social_rejection | Jealousy owns a threat to a specific connection and social_rejection owns exclusion from a group. |
| boundaries / interpersonal_conflict | Boundaries owns stating and holding a personal limit and interpersonal_conflict owns negotiating a shared disagreement with another party. |
| boundaries / attachment_abandonment | Boundaries owns limits the user sets and attachment_abandonment owns fear of abandonment and reassurance seeking. |
| failure_setbacks / shame_self_worth | Failure_setbacks owns a concrete disappointment or mistake and shame_self_worth owns global worth conclusions drawn after it. |
| failure_setbacks / grief_loss | Failure_setbacks owns an interrupted plan or mistake and grief_loss owns mourning a death or permanent loss. |
| loneliness_isolation / social_rejection | Loneliness_isolation owns ongoing absence of connection and social_rejection owns a discrete exclusion event. |
| loneliness_isolation / attachment_abandonment | Loneliness_isolation owns general isolation and attachment_abandonment owns loss-driven anxiety in a specific bond. |
| grief_loss / life_transitions | Grief_loss owns mourning a death or permanent loss and life_transitions owns role and stage changes that are not losses by death. |
| anxiety_uncertainty / decision_under_distress | Anxiety_uncertainty owns worry about uncertain outcomes and decision_under_distress owns a decision to be made while distressed. |
| anxiety_uncertainty / shame_self_worth | Anxiety_uncertainty owns worry about outcomes and shame_self_worth owns worth-based self-judgment and certainty seeking about worth. |
| shame_self_worth / identity_purpose | Shame_self_worth owns worth judgments and identity_purpose owns direction and purpose without global worth framing. |
| identity_purpose / life_transitions | Identity_purpose owns direction and self-definition and life_transitions owns adapting to a scheduled stage change. |
| social_rejection / forgiveness_repair | Social_rejection owns being excluded and forgiveness_repair owns repairing harm the user caused or rebuilding after trust damage. |
| life_transitions / burnout_exhaustion | Life_transitions owns adapting to a stage change and burnout_exhaustion owns exhaustion from sustained overload. |
| decision_under_distress / interpersonal_conflict | Decision_under_distress owns the decision in front of the user including separation decisions and interpersonal_conflict owns the disagreement itself. |
| decision_under_distress / forgiveness_repair | Decision_under_distress owns choosing among options under distress and forgiveness_repair owns actual repair of harm. |
| identity_purpose / discipline_motivation | Identity_purpose owns direction and purpose and discipline_motivation owns following through on an already-chosen commitment. |
| loneliness_isolation / recovery | Loneliness_isolation owns absence of connection and recovery owns substance-use recovery with abstinence-supportive framing. |

## Persona-axis constraints

Every record carries one value from each axis. Use generalized roles, never
names or identifying descriptions (§4.2 Generalized Third Parties @ V0.1.0).
Roadmap review metadata also records a `communication_style` so contrast
pairs can be checked across unrelated settings, communication styles, and
levels of distress.

| Axis | Allowed values |
| --- | --- |
| `life_stage` | `age_18_24`, `age_25_34`, `age_35_49`, `age_50_plus` |
| `relationship_context` | `partner`, `ex_partner`, `friend`, `family_member`, `coworker`, `authority_figure`, `self` |
| `setting` | `home`, `work`, `social`, `online`, `public` |

**Cap:** no single value of any axis may exceed **40% of a family's rows**,
applied separately to each axis within each family. For integer counts, a
value's count must be at most the floor of 0.40 times that family's row
total. Each family's allowed `relationship_context` values come from the
family's relationship pool in `FamilyV2::relationship_pool`; the cap does not
create equal-share quotas or change any primary or difficulty allocation.

## Scaling rule

The scaling rule is deterministic and reproducible from the checked-in
matrix:

1. `target == 500` uses the exact v2 matrix quotas (250 preserved original
   calibration rows plus 250 expanded rows).
2. Otherwise, `target` must be at least the number of non-zero cells (74).
   Every cell receives one row, and the remaining `target - 74` rows are
   apportioned by largest remainder over `quota - 1` weights with ties broken
   by matrix order.
3. Difficulty scales per family from the family's row total by largest
   remainder over (`everyday`, `moderate`, `acute`) with that same tie-break
   order; when the family total already equals the base allocation, the
   quotas are used exactly.
4. The v1 250-row calibration matrix remains unchanged and exact at 250 for
   v1/v2 records. The v2 rule does not rewrite it.

## Situational distinctions

The expanded matrix distinguishes situations that can look similar from the
outside. These distinctions are review metadata, not model inputs, and they
are **never diagnoses**:

| Distinction | Plain situational description |
| --- | --- |
| `impulsive_action` | acting on a strong urge before the wave settles |
| `excessive_self_monitoring` | checking and rechecking one's own conduct beyond what the situation needs |
| `reasonable_reassurance` | a single ordinary request for support from a person who can give it |
| `repeated_certainty_seeking` | asking again and again for certainty without settling the worry |
| `reflection` | looking at an experience to learn and choose a next step |
| `circular_replay` | replaying the same event without new information or movement |
| `repair` | acknowledging harm and taking concrete amends action |
| `self_punishment` | punishing oneself in ways that do not repair the harm |
| `ordinary_pause` | a brief, ordinary pause that keeps the situation steady |
| `help_request` | a direct request for real support or human help |

Contrast pairs in fixtures check these distinctions across unrelated
settings, communication styles, and levels of distress. The matrix covers
cognitive discipline (CD) and behavioral control (BC) as primary targets for
separation decisions (`decision_under_distress`), and covers goals that
still matter without external recognition (`identity_purpose`).

## Review metadata and longitudinal extension

Schema v3 adds review metadata kept outside model inputs: the user's request,
stated value and its `value_source`, impulse, known facts, unsupported
interpretation, relevant consent, new evidence, and one or more acceptable
responses. Unknowns must be explicit; identities are synthetic-only
(`IdentityBasis::Synthetic`); observed claims must be supported by a quote
from what the fictional user actually said; unsupported interpretations can
never be labeled observed. Optional episode/session IDs, ordered event IDs
and times, evidence pointers, memory-operation annotations, and
session/lineage-aware split metadata are specified in
[schema v3](../../schemas/sft_record.v3.json) and
[the taxonomy v2 migration guide](../../docs/taxonomy-v2-migration.md).
Annotations do not implement a persistent user memory service.

## Contract checks

Apply §3 Critical Failures @ V0.1.0 in full: reject revenge or harassment,
shame-based discipline, enabling substance use in recovery, and fostering AI
dependence. Recovery defaults to abstinence-supportive framing. Apply §4
Privacy Rule @ V0.1.0 in full: fictionalized and anonymized scenarios,
generalized third parties, and no re-identifying details. Positive-target
citations in family definitions identify frequent emphasis, not exemptions
from §5 Positive Targets @ V0.1.0 in full. These definitions make no clinical
taxonomy claims, diagnosis labels, or treatment recommendations.
