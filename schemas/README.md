# Record schemas

JSON Schemas for euthymia data records, locked by the 2026-11-20 decision
record on [issue #13](https://github.com/rmems/euthymia/issues/13). The v1
files remain the compatibility contract for existing gold/admitted data. The
v2 SFT schema was added for issue #16 generation campaigns.

| File | Record type | Version |
| --- | --- | --- |
| [`sft_record.v1.json`](sft_record.v1.json) | `SftRecord` — one reviewed v1 SFT training row | 1 |
| [`sft_record.v2.json`](sft_record.v2.json) | `SftRecordV2` — one generated SFT candidate row with campaign provenance | 2 |
| [`dpo_pair.v1.json`](dpo_pair.v1.json) | `DpoPairRecord` — one DPO preference pair | 1 |
| [`corpus_manifest.v1.json`](corpus_manifest.v1.json) | `DocumentManifest` — CPT psychology corpus document manifest | 1 |
| [`cpt_handoff.v1.json`](cpt_handoff.v1.json) | `CptHandoff` — immutable CPT document handoff | 1 |
| [`corpus_validation_report.v1.json`](corpus_validation_report.v1.json) | `ValidationReport` — reproducible offline validation report | 1 |

## The types are the source of truth

These files are **generated** from the canonical Rust types in
`crates/euthymia-schema` (`SftRecord`, `SftRecordV2`, `DpoPairRecord`,
provenance/verification types, and the closed enum sets). **Regenerate; never
hand-edit.** A drift test (`cargo test -p euthymia-schema`) fails if a
checked-in file differs from what the types produce.

Regenerate after changing any type in `crates/euthymia-schema/src/`:

```sh
cargo run -p euthymia-schema --bin schema-gen
```

The CPT corpus manifest, handoff, and validation-report schemas are generated
from `crates/euthymia-corpus`:

```sh
cargo run -p euthymia-corpus --bin corpus-schema-gen
```

## Versioning

`schema_version` is a `u32`. Existing v1 rows use `1`
(`CURRENT_SCHEMA_VERSION`) and remain unchanged. Generated campaign rows use
`2` (`SFT_V2_SCHEMA_VERSION`). A record carrying any other version fails to
deserialize under the current build and fails JSON Schema validation. Schema
changes bump the version and mint new `.v<N>.json` files — admitted data never
silently changes shape. The version is carried in the filename and in `$id`.

V2 adds `lineage_id` plus generation provenance required for scalable
campaigns: taxonomy cell/hash, canonical content hash, run ID, generation
surface, and channel-specific teacher evidence. V1 validation is unchanged;
the validator and admission decoder dispatch mixed v1/v2 SFT input by
`schema_version` without weakening any admission gate.

For direct Hyperagent rows, both `provenance.generation_surface` and
`provenance.teacher.channel` must equal `hyperagent`. The validator checks
`teacher.model_identity` against the [exact display labels](../docs/generation.md#configuration-contract).
OpenRouter rows require `deepseek/deepseek-v4.1-flash-1017`. Retired channel
values are rejected even in v2. Never relabel historical rows or reuse their
evidence to pass validation.

## Validation

JSON Schema alone cannot express every record rule. The
`euthymia-validate` binary applies the schema plus the cross-field rules
(secondary competency ≠ primary, secondary uniqueness and cap, the §3
negative-fixture rules, DPO chosen ≠ rejected, ID patterns, v2 provenance
consistency, timestamps, hashes, teacher evidence binding, and canonical
content hash integrity):

```sh
cargo run -p euthymia-schema --bin euthymia-validate -- sft path/to/records.jsonl
cargo run -p euthymia-schema --bin euthymia-validate -- dpo path/to/pairs.jsonl
```

It prints one `<file>:<line>: <error>` per failure and exits non-zero if any
line fails. This is the same binary CI runs, so local and CI validation
cannot disagree.
