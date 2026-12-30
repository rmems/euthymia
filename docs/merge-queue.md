# Merge queue

After the guardrails land on `main` and Mergify reports the expected
conditions, provision the `mergify-ready` label. Before opting a PR in:

1. Record the PR head and current `main` SHAs. Bring the head up to date and
   confirm that any native stack dependencies have landed.
2. Verify that Rust CI, CodeFactor, Codacy, CodeScene, Blocks and Kilo all
   report success from their expected publishers on that head.
3. Record completed review evidence for required reviewers that lack a reliable
   success check, including Codex security review and CodeRabbit. Include
   any additional requested reviews, such as Vortex, Greptile, or Amazon Q.
   Pending reviews, quota limits, skipped reviews and outstanding findings
   keep the PR on hold. Confirm that requested reviews and unresolved threads
   are cleared.
4. Post the `euthymia/reviewed-head` commit status on the reviewed SHA, linking
   to the recorded evidence. Apply `mergify-ready`, then request the queue
   manually as `rmems` with `@mergifyio queue`.

A push or a change to the base invalidates qualification. Cancel any pending
queue request and remove `mergify-ready` before repeating the checks and making
a fresh request. Keep Test Engine in collection-only mode.

## CodeFactor

Keep analysis enabled for `main` and PRs. Keep security, complexity and
duplication checks enabled. Euthymia has no repository-specific CodeFactor
suppressions or exclusions. If a future exclusion is necessary, use the
documented [Ignore Files settings](https://docs.codefactor.io/common-tasks/ignoring-files/)
for verified generated, vendor or build output. Use CodeFactor's documented
[analysis-tool configuration](https://docs.codefactor.io/bootcamp/analysis-tools/)
for any tool-specific settings.
