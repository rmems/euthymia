# Merge queue

The proposed queue is disabled by the `number=0` condition. A separate,
reviewed activation change must replace that hold with a verified review
evidence gate before anyone provisions or applies `mergify-ready`.

## Activation requirements

- Verify an active GitHub ruleset or branch protection for `main` that restricts
  updates to the guarded Mergify path. Verify that direct pushes, native GitHub
  merges and other integrations cannot update `main` outside that path, and
  that Mergify can squash a fully qualified PR. A successful configuration check
  alone does not establish either property.
- Use a dedicated, trusted GitHub App for the review evidence check. At queue
  entry and merge, require a publisher-qualified check that verifies the
  repository, PR number, head SHA, base ref and base SHA. Prove that a check
  accepted for one PR cannot qualify another PR sharing its head and that
  retargeting, a new head or an advancing base invalidates old evidence. Missing,
  stale or wrong-publisher evidence must hold the queue. Keep the hold until
  these cases and a qualified case have been verified.
- Keep Test Engine in collection-only mode. Verify that Mergify is applying the
  expected conditions on `main` before provisioning the opt-in label.

## Qualifying a pull request after activation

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
4. Verify the trusted App's review evidence check for this PR, head and base.
   Apply `mergify-ready`, then request the queue manually as `rmems` with
   `@mergifyio queue`.

A push or a change to the base invalidates qualification. Cancel any pending
queue request and remove `mergify-ready` before repeating the checks and making
a fresh request.

## CodeFactor

Keep analysis enabled for `main` and PRs. Keep security, complexity and
duplication checks enabled. Euthymia has no repository-specific CodeFactor
suppressions or exclusions. If a future exclusion is necessary, use the
documented [Ignore Files settings](https://docs.codefactor.io/common-tasks/ignoring-files/)
for verified generated, vendor or build output. Use CodeFactor's documented
[analysis-tool configuration](https://docs.codefactor.io/bootcamp/analysis-tools/)
for any tool-specific settings.
