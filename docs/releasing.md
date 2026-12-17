# Releasing froot

Merge changes into `main` with Conventional Commit messages.
[release-please](https://github.com/googleapis/release-please-action)
maintains a release pull request. Publish `v0.1.0` locally from the tag it
creates. For later versions, **merging the release PR authorizes publication
to crates.io**.

## What runs

Opening or reopening a pull request runs [all checks](../.github/workflows/portable-tests.yml).
Every push to the PR branch runs them again, regardless of the source
or target branch. The [release workflow](../.github/workflows/release.yml)
runs the same checks on every push to `main`. Only `main` can release.

- Linux runs formatting, Clippy and rustdoc with stable Rust. Native tests
  run on x86-64 and Arm64 hosts for Linux, macOS and Windows. They cover
  the default codecs, no codecs and the pure Rust writers.
- Rust 1.88 tests the extracted Cargo package and the external consumer,
  then compiles all 24 codec combinations.
- The pinned Nix shell builds the guide and runs the independent CERN ROOT
  checks. See [developer notes](development.md#independent-root-checks)
  for local commands.

After these checks pass on `main`, release-please opens or updates the PR.
It updates `Cargo.toml`, both lockfiles, `CHANGELOG.md` and the
[version manifest](../.release-please-manifest.json). When its PR merges
and the checks pass, release-please creates the tag and GitHub release.
The workflow skips the crates.io job for `v0.1.0`. For each subsequent
release, that job verifies the tag's commit against the tested revision
and checks its version against both manifests.

Dependabot checks the pinned action revisions weekly. When reviewing a
release-please update, check the external consumer lockfile as well. Its
TOML selector reads the parser’s `name.value` field to find the `froot`
entry even if the order of packages changes.

## Credentials and repository settings

1. Create a [fine-grained GitHub token](https://github.com/settings/personal-access-tokens/new)
   for `denehoffman/froot` only. Grant **Contents**, **Issues** and
   **Pull requests** read and write access. Store it as the Actions repository
   secret `RELEASE_PLEASE_TOKEN`. This lets the release PR trigger CI
   automatically. Rotate the token before it expires.
2. Create a GitHub environment named `crates-io`. Restrict deployments to
   the **branch** `main` where the repository plan permits it. The job runs
   on `main` and checks out the release tag inside the job. A required
   reviewer can add a final approval before upload.
3. Protect `main` with required checks. Allow the release identity to create
   `v*` tags and protect published tags against changes and deletion.
   The workflow uses GitHub's built-in read token for checkout.

### First publication from a local checkout

Verify your email on crates.io. The local Cargo token needs **Publish new
crates** (`publish-new`) permission for `froot`. If necessary, create a
[short-lived token](https://crates.io/settings/tokens) scoped to `froot` and
save it with `cargo login --registry crates-io`. Keep it off GitHub.

Start with the empty version manifest. The [configuration](../release-please-config.json)
sets the initial release to `0.1.0` and starts the history at the previous
tip of `main`. For a concise first entry, squash the initial PR with
a title such as `feat: read and write CERN ROOT files from Rust`.
The generated changelog retains the hand-written highlights. Review the
version and notes before merging the release PR.

Once release-please creates the GitHub release, check out the exact tag in
a clean worktree. Confirm that the printed commit matches the successful
release workflow run.

```sh
git fetch origin tag v0.1.0
git worktree add --detach ../froot-v0.1.0 refs/tags/v0.1.0
cd ../froot-v0.1.0
git rev-parse HEAD
cargo publish --locked --registry crates-io --dry-run
```

When the dry run succeeds and you are ready to publish, run the following
command from that same worktree.

```sh
cargo publish --locked --registry crates-io
```

### Subsequent publications

After 0.1.0 appears on crates.io, add a GitHub Actions
[Trusted Publisher](https://crates.io/docs/trusted-publishing) in the
crate's settings before merging the next release PR. If you created a
token solely for the first upload, revoke it.

| Field | Value |
| --- | --- |
| Repository owner | `denehoffman` |
| Repository | `froot` |
| Workflow filename | `release.yml` |
| Environment | `crates-io` |

Only the publishing job has `id-token: write`. The auth action exchanges
GitHub's identity token for a temporary crates.io token and revokes it
when the job finishes.

Before 1.0, compatible features and fixes increment the patch version.
A breaking change marked with `!` or `BREAKING CHANGE` increments the
minor version. When changing the compatibility range, update the
dependency examples in the README and guide.

## If an upload fails

Check the version on crates.io first. If it already exists, the upload
succeeded. For a failed initial upload, correct the local issue and retry
from the same tag. For later releases, fix the environment or Trusted
Publisher settings and use **Re-run failed jobs** on the original release
run. Re-running release-please after tag creation will not produce a second
release event. Never move a published tag.
