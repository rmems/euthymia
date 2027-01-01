# Offline #19 membership check

Use this check after verifying an admitted release and before Agoge consumes its
pinned train and validation artifacts. The [offline SFT admission preflight](agoge-forger-compat.md#offline-sft-admission-preflight-rm-875)
combines this check with source admission and projection checks. This command
returns a nonzero exit status on
missing or invalid evidence and reports shared stable identities or content
hashes without printing row text.

The benchmark owner supplies a separate `euthymia.benchmark-membership.v1`
JSON manifest. It has three fields.

- `schema_version` is `euthymia.benchmark-membership.v1`.
- `benchmark_sha256` is the lowercase SHA-256 of the independently frozen
  benchmark artifact.
- `members` is a nonempty array. Each member has a unique `canonical_id`, a
  `lineage_id`, an optional `group_id`, and a lowercase `content_sha256`.

Keep the membership manifest under the benchmark owner's access controls.
The manifest holds IDs and hashes only. Its SHA-256 pins the exact manifest
bytes. Obtain that pin from trusted handoff metadata and supply the separately
frozen benchmark artifact SHA-256. The verifier checks both pins and reads
only the membership manifest, train JSONL and validation JSONL. It opens no
benchmark payload, makes no requests and writes no files.

Use Agoge's `normalized-training-payload-v1` hash for `content_sha256`.
It hashes the UTF-8 bytes of compact JSON with one field, `{"text": ...}`, with
non-ASCII characters preserved and no trailing newline. Hash the exact
model-independent text before tokenization. Do not hash raw JSONL lines for
content identity or use Euthymia's full-record provenance hash. Separately
pin the exact bytes of each train and validation file. The command reports a
partition digest mismatch before any malformed-row diagnostic for that partition.

Each JSONL row must provide `canonical_id`, `lineage_id`, and pre-rendered `text`.
For admitted Euthymia SFT rows, use the admitted `scenario_id` as `canonical_id`
and copy `lineage_id` unchanged. Preserve a `group_id` where the handoff
declares one in the reviewed split metadata. Set `text` to `User: ` followed
by the exact `user_message`, a newline, `Assistant: `, and the exact
`response`. The [generic chat projection](agoge-forger-compat.md#public-agoge-projection)
uses `messages` for chat consumers. This check accepts only the pre-rendered
partitions that Agoge will consume by the same pins. Use the same identity
namespaces and text projection on the benchmark and training sides.

A pass for these pre-rendered SFT partitions covers the supplied text. The
preference handoff in #26 requires membership evidence for both the chosen
and rejected completions with their prompt. An extra text field on a
preference row does not establish that evidence.

```sh
cargo run --offline --locked -p euthymia-schema --bin euthymia-check-held-out -- \
  --benchmark-membership "$MEMBERSHIP_JSON" \
  --benchmark-membership-sha256 "$MEMBERSHIP_SHA256" \
  --benchmark-sha256 "$BENCHMARK_SHA256" \
  --train "$TRAIN_JSONL" --train-sha256 "$TRAIN_SHA256" \
  --validation "$VALIDATION_JSONL" --validation-sha256 "$VALIDATION_SHA256"
```

An identity chain that connects training to the benchmark must have a shared
canonical ID, lineage ID, group ID or content hash at the boundary. The check
reports up to eight boundary matches, with up to four held-out IDs per match
and counts for omitted matches and IDs. Long identities are shortened in the
diagnostic. Every overlap still rejects the input after both partition pins pass.

Agoge still needs to verify admission, permissions and privacy at its training
entrypoint and consume the exact checked inputs. The benchmark owner must
verify that the manifest covers the full frozen artifact. The public
[regression cases](reflection-review.md#public-regression-and-restricted-19-controls)
are exposed development evidence and cannot supply that manifest. A passing
check establishes disjointness for the supplied membership and exact content.
Semantic and near-duplicate review remains part of benchmark qualification.
