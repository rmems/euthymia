# Merge queue

The proposed queue is disabled by the `number=0` condition. A separate,
reviewed activation change must replace that hold with a verified review
evidence gate before anyone provisions or applies `mergify-ready`.

## Activation requirements

1. Prepare and review a replacement for the hold. Require a check from a
   dedicated, trusted GitHub App at queue entry and merge. The gate must verify
   the repository, PR number, head SHA, base ref and base SHA. Accept Rust CI
   evidence only from the approved workflow definition for that head. If a PR
   changes the workflow, review and approve the new definition before trusting
   its result. Rehearse in a separate, approved repository with equivalent
   GitHub protections. Put the proposed activation policy on that repository's
   default branch, `main`, and target rehearsal PRs there. Mergify
   [loads its policy from the repository's default branch](https://docs.mergify.com/configuration/file-format/),
   so a temporary branch in Euthymia would still use the production hold.
   Confirm Mergify can squash a qualified PR and GitHub denies direct pushes
   and native merges. Missing, stale or wrong-publisher evidence must hold the
   queue. Verify that a check for one PR cannot qualify another PR sharing
   its head. Retargeting, a new head or an advancing base must require fresh
   evidence.
2. Keep the production queue on hold until the rehearsal passes and `main` has
   an authorized, independently protected PR merge path. Use that path to
   land the reviewed activation change before making Mergify the only merge
   path. If no such path exists, stop with the hold in place. Preserve all
   existing protections, hold ordinary merges, and keep `mergify-ready` unused
   during the cutover.
3. Confirm Mergify has loaded the tested policy from `main`, then verify the
   active GitHub rules for `main` restrict updates to the guarded Mergify path.
   Confirm direct pushes, native GitHub merges and other integrations cannot
   update `main` outside that path before provisioning the opt-in label.
   Keep Test Engine in collection-only mode.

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
