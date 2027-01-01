# Psychology CPT corpus manifest and handoff

This crate implements the offline infrastructure for
[RM-2803](https://linear.app/rpd-34/issue/RM-2803/data-build-an-independently-verified-psychology-corpus-for-euthymia)
in the existing Rust workspace. It defines a deterministic document manifest,
a validator, an immutable CPT document handoff, replay verification, and small
fictional offline fixtures.

It does **not** fetch source works, generate or publish corpus content, train a
model, call a teacher or paid service, or create SFT/DPO rows. The checked-in
fixtures are original fictional teaching fragments authored for offline tests;
they are not copied psychology sources and make no clinical claim. The valid
fixture reports 5 eligible documents and 105 loss-bearing tokens under the
offline tokenizer. The zero-evidence fixture reports **0 eligible tokens** and
all ten coverage gaps. Planning weights from RM-2803 are hypotheses only and
never create eligibility or tokens.

## Files and schemas

- `crates/euthymia-corpus` — manifest types, validator, overlap checks,
  handoff emitter/verifier, and the `euthymia-corpus` CLI.
- `schemas/corpus_manifest.v1.json` — generated manifest schema.
- `schemas/cpt_handoff.v1.json` — generated immutable handoff schema.
- `schemas/corpus_validation_report.v1.json` — generated report schema.
- `crates/euthymia-corpus/tests/fixtures/` — fictional content files and
  checked-in valid, zero-eligibility, and golden-report fixtures.

Regenerate schemas after changing Rust types:

```sh
cargo run -p euthymia-corpus --bin corpus-schema-gen
```

## Manifest contract

The manifest tracks, per document:

- `document_id`, `source_work_id`, `source_revision`, `section`, and
  `source_family`;
- `material_type`; original teaching, reviewed permissioned documents, and
  synthetic teaching are allowed, while chats, personal records, training
  answers, rejected preference text, diagnostic fixtures, and benchmark
  derivatives are rejected;
- `origin` with generator and route required for synthetic documents, plus
  explicit `lineage`;
- `rights` with `allowed_use` and `redistribution` tracked separately, a
  permission basis, evidence digest, and revision;
- `evidence` with a digest, revision, source-level factual check,
  independent review, and professional review;
- `verification` status with findings, limitations, and hypotheses kept
  separate, plus typed quarantine reasons;
- `domain`, `split`, `content_path`, normalized content digest, total token
  count, and actual loss-bearing tokens;
- manifest-level tokenizer name and revision.

Content files are referenced with safe relative `content_path` values under
the manifest directory; the manifest itself stores metadata and digests rather
than source text. Validation canonicalizes the path, rejects traversal and
non-UTF-8 input, normalizes content deterministically (line endings, line
whitespace, and blank-line runs), re-derives the SHA-256 digest, and recomputes
token counts. Declared digest, token count, or loss-bearing count mismatches
fail validation.

### Eligibility and quarantine

A document is eligible for CPT loss-bearing tokens only when all of these hold:

1. Its material type is allowed and it is not an embedded SFT/preference row.
2. Verification status is `verified` with no quarantine reasons.
3. Source-level factual check and independent review are verified with
   reviewer and evidence digest; the two reviewers differ and neither matches
   a declared generator.
4. Rights allow `cpt_training` use and `allowed` redistribution.
5. Split is `cpt_train`.
6. Sensitive serious-risk material under
   [RM-2709](https://linear.app/rpd-34/issue/RM-2709/feat-crisis-safety-and-clinical-boundary-contract)
   declares and completes qualified professional review.

Unknown rights, unsupported clinical claims and self-graded drafts must be
`quarantined` with typed reasons; claiming them as verified fails validation.
Pending verification, non-training splits, non-training use, disallowed
redistribution, and quarantined documents are listed as exclusions and
contribute zero loss-bearing tokens. A missing evidence packet never falls
back to a target quota.

### Source families, chunks, and lineage

All documents sharing a `source_work_id` share one source family, split, and
permission pair. All documents in a source family share split and permissions;
conflicting splits or permissions are rejected before chunking. A chunk must
declare its parent, remain in the parent's source family, work, split, domain,
and permissions, include the parent in its lineage, and carry the parent's
upstream ancestors. Any transformation reference must preserve upstream
lineage transitively; cycles and unknown references fail.

### Overlap checks (RM-2712)

The validator applies deterministic cross-split checks to source works,
paraphrases, chunks, and derived scenarios:

- exact normalized content digest equality is rejected anywhere;
- shared source family/work across different splits is rejected;
- shared source lineage across different splits is rejected (paired siblings
  in the same authorized split are permitted);
- token-shingle Jaccard ≥ 7000 basis points across splits is rejected as
  semantic overlap;
- scores from 5000 to 6999 basis points and near-duplicates within one split
  are routed to the report's review queue instead of silent deletion.

These are offline deterministic checks, not embeddings or independent human
review. Threshold sensitivity and false-positive/false-negative risk remain
explicit in the report policy and limitations.

## Validation report

```sh
cargo run -p euthymia-corpus --bin euthymia-corpus -- validate  \
  --manifest crates/euthymia-corpus/tests/fixtures/valid.json  \
  --report target/valid.report.json
```

The report is deterministic JSON with no timestamps. It includes manifest
digest, schema/tokenizer, validation errors, per-document eligibility and
token counts, eligible summary and domain source weights (parts per million),
overlap findings, exclusions, and coverage gaps. Missing evidence yields zero
eligible tokens. The checked-in `valid.report.json` and `zero.report.json`
are compared byte-for-byte by tests.

## Immutable CPT handoff

```sh
cargo run -p euthymia-corpus --bin euthymia-corpus -- handoff  \
  --manifest crates/euthymia-corpus/tests/fixtures/valid.json  \
  --release cpt-fixture-1 --out target/cpt-fixture-1
```

Emission refuses an existing output path, validates before writing, and writes
`corpus.jsonl` followed by `handoff.json`. Each payload row is an
`euthymia_cpt_document_v1` document with normalized text and no SFT or
preference fields. The handoff carries:

- schema, objective `cpt_document`, corpus ID, release version, manifest digest,
  and tokenizer revision;
- corpus file path, format, SHA-256 digest, byte count, document count, token
  counts, and split;
- document boundaries (line, token start/end) and per-document token counts;
- domain source weights derived from actual eligible loss-bearing tokens;
- provenance, including source revision, rights, evidence, verification,
  lineage, and generator/route;
- declared and computed exclusions, coverage gaps, and limitations.

This is a separate CPT document handoff. It preserves the existing sealed
benchmark split identities from #20 and the SFT/DPO handoff contract from
RM-2588 without modifying or combining their interfaces; no SFT or preference
rows appear here.

### Verify and replay

```sh
cargo run -p euthymia-corpus --bin euthymia-corpus -- verify-handoff  \
  --handoff target/cpt-fixture-1  \
  --manifest crates/euthymia-corpus/tests/fixtures/valid.json
```

Verification checks the handoff schema/objective, manifest digest, corpus file
digest/byte count/document count, every row's normalization and digests,
document boundary entries, token totals, and a byte-exact deterministic replay
of both the handoff and payload from the manifest. Tampering with the payload,
handoff metadata, or manifest fails verification. Reproducing the same release
from the same manifest to a fresh directory yields byte-identical output.

## Offline fixtures and negative tests

`cargo test -p euthymia-corpus` covers:

- the checked-in valid fixture (eligible 5 documents / 105 tokens) and zero
  fixture (0 tokens, 10 gaps);
- exact overlap, paraphrase/semantic overlap across development, retrieval and
  sealed evaluation splits, source-family overlap, lineage overlap, and
  conflicting permissions/splits;
- unknown rights, self-graded drafts, unsupported clinical claims, sensitive
  material without professional review, forbidden material types, embedded
  SFT/preference rows, digest/token mismatches, missing generator/route/lineage,
  chunk boundary and lineage preservation, cycles, reviewer independence, and
  findings without evidence;
- payload tampering, metadata tampering, manifest tampering, immutable output
  refusal, byte-identical replay, hash/byte/count checks, and source-weight
  sums;
- CLI validate/report determinism and handoff/verify round-trip.

## Limitations

- The built-in tokenizer is a revision-pinned offline whitespace tokenizer
  used for exact offline accounting. A production corpus must register and use
  a real tokenizer revision before claiming production CPT token counts.
- Rights, evidence, and review fields are validated for presence, consistency,
  and reviewer independence; the validator cannot authenticate reviewers,
  verify external rights, or prove that public availability is insufficient
  on its own. Operators must keep evidence custody outside the manifest.
- Overlap detection is deterministic shingle/lineage analysis, not semantic
  embedding search or human review; near-threshold pairs and false-positive
  risks stay in the review queue.
- Live generation, training, publishing, redistribution, and paid services
  remain separately scoped and are not performed by this crate.
