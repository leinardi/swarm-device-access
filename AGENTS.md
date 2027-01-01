# AGENTS.md

## What this is

A small **Linux-only** daemon that injects cgroup BPF device-allow rules into containers that
bind-mount `/dev/...` paths. Solves the Docker-Swarm gap where `devices:` / `device_cgroup_rules:`
are silently ignored.

Since 2.0 it is written in Rust: a Cargo workspace with the root package (the `swarm-device-access`
library and binary), `meta` (repository meta-tests) and `testenv` (the integration harness). It
calls Linux interfaces (`openat2`, pidfds, `bpf(2)`, cgroup v1 and v2) with no fallback, so it
builds and its tests run on Linux only. [`docs/internal/rust-port.md`](docs/internal/rust-port.md)
is the permanent record of its design, its crates and the provenance of every reused component. The
behaviour it keeps from the Go 1.x daemon, and the numbered differences (Q1 and later), are listed
in [Migrating from 1.x](docs/migration.md).

## Common commands

```bash
make verify          # every check a change has to pass: build, fmt check, clippy (-D warnings), tests, docs
make rust-test       # cargo test --workspace --locked (meta-tests included)
make rust-fmt        # cargo fmt --all
make rust-deny       # cargo deny --workspace check (network); rust-deny-offline leaves out the advisories
make check           # pre-commit on all files: the authoritative local gate, as CI's pre-commit-all
make check-stage     # pre-commit on the staging area only
make pre-commit-install  # install the pre-commit and commit-msg hooks
make rust-release-dist   # static musl amd64 and arm64 binaries into dist/, then checksums.txt (pinned zig and cargo-zigbuild on PATH)
make image-build-test    # the image's prebuilt target from dist/, then its tests (IMAGE_PLATFORM, IMAGE_TEST_TIER full, reduced or smoke)
make docker-build    # the image's default target, which compiles the binary itself (docker-run runs it)
make docs-build      # the documentation site, strict (docs-serve previews it)
make help            # every target with its one-line description
```

Every image build pulls the `dhi.io` bases, so it needs a `docker login dhi.io`. So do the
integration tests, with a live Docker daemon ([`docs/testing.md`](docs/testing.md)):

```bash
make test-integration                   # the testenv suite against a freshly built image; dry-run tests
make test-integration SDA_IT_ENFORCE=1  # plus the enforcement tests and the Go-to-Rust upgrade gate (sudo -n); throwaway hosts only
make sweep-test-leaks                   # remove containers and images left behind by killed runs
```

Single test:

```bash
cargo test --locked --lib systemd::tests
```

The Makefile pulls shared snippets from `leinardi/make-common@v1` into `.mk/` on first run.
Repo-local targets go in their own `.mk/<fragment>.mk`, listed in the Makefile's `MK_LOCAL_FILES`;
never add recipes to the Makefile itself.

pre-commit builds droast, the Dockerfile hook, from source, which needs `cargo`, and droast runs the
`shellcheck` on PATH: install the release the `shellcheck-py` hook wraps.

The Makefile records the zig, cargo-zigbuild and `rust-std` pins of the release binaries, and the
Dockerfile, `ci.yaml` and `release.yaml` carry copies, which `meta/tests/toolchain.rs` keeps equal.
The image's `prebuilt` target COPYs those binaries, so the image binary is the release asset byte
for byte.

The meta crate's tests (`meta/tests`, run by `make rust-test`; they need `jq`) guard the tooling and
the boundaries of the Rust code; the comment at the top of each says what it refuses. They never
skip, and each has a negative control, here or beside the shared check in rust-common's `repo-meta`.
A new one needs one too, and its scratch repository runs git through
`testenv_core::gitenv::isolate`.

### Generated or vendored: never hand-edit

- `.mk/{docker,help,password,pre-commit,rust,rust-release,image,zensical}.mk` and
  `scripts/bootstrap-mk-common.sh`: fetched from make-common (under its MIT license) and refreshed
  with `make mk-common-update`; a change is ported upstream.
- `src/cgroup/{api,ebpf,v1,v2}.rs` are not vendored, but keep NVIDIA's original copyright header
  (Apache 2.0): don't relicense or reformat that block.

## Architecture

[`docs/architecture.md`](docs/architecture.md) has the flow diagram, the reconcile path, the
coordinator, the watchers, the BPF program structure and the responsibility of every module. Read
its section before changing one. The map:

| Path | What it is |
| --- | --- |
| `src/main.rs`, `src/run.rs` | the entrypoint: startup checks, wiring, the `SIGHUP` reload, `launch` dispatch, one shutdown budget from the first signal |
| `src/cli.rs`, `src/cli/settings.rs`, `src/config`, `src/policy` | flags, settings merge and validation, the strict YAML loader and runtime store, mode, labels and globs |
| `src/daemon` | the Docker event loop, and the `Coordinator`, the single owner of reconciliation passes |
| `src/processor` | `Processor::reconcile`, the one idempotent path: inspect, compute the complete desired set, apply it |
| `src/cgroup` | applies device rules on cgroup v1 (`devices.allow`, `devices.deny`) and v2 (the owned wrapper around the runtime's BPF filter); partly ported from NVIDIA, touch with care |
| `src/launcher` | `launch` mode, which the unprivileged Swarm service runs: creates the privileged daemon container and supervises it |
| `src/docker` | the daemon's read-only `DockerApi` |
| `src/systemd.rs`, `src/hotplug.rs` | the systemd reload and `/dev` watchers, which only request passes |
| `src/metrics`, `src/server.rs` | the `Recorder`, and `/metrics`, `/healthz` and `/readyz` |
| `meta`, `testenv`, `tests` | the repository meta-tests, the integration harness, and the tests against the 1.x captures |

## Invariants

The `adversarial-review` skill has these in full, with what a reviewer looks for; the
`trust-boundary` skill has the rules on input and privileges.

- **A device is granted only when a `/dev` bind mount backs it and the policy allows it.** Anything
  uncertain yields the empty set, never a wider or a partly known one.
- **Every trigger goes through `Processor::reconcile`**, by way of `process_one`, and only the
  coordinator runs passes: signals, reloads and watchers request one. A `/dev` event is a hint; no
  name read from it becomes a rule.
- **Passes always re-apply** every running container. The coordinator's `processed` map skips only
  start events that an enumeration already covered.
- **Docker events are subscribed to before the first listing**, so no container falls between the
  two.
- **A systemd reload counts on its completion edge only** (`active=false`): the start edge races the
  cgroup wipe.
- **The cgroup and BPF mutation is one blocking transaction** under the processor lock, awaited to
  completion even when its caller is dropped or timed out.
- **Cgroup v2 swaps, never stacks**: an apply replaces this daemon's wrapper, which is ours only
  when it regenerates byte for byte, and keeps one wrapper per distinct runtime filter. Its
  encoding stays identical to 1.x's.
- **The drift check only looks.** Every 5 s it reads back the cgroups the daemon granted devices in;
  what changed there is reconciled like anything else, never repaired in place.
- **The daemon only reads from Docker.** `src/docker` reaches bollard through rust-common's
  `docker-client`, sends `GET` only and dials only the configured unix socket. The shipped binary's
  only Docker writes are in `src/launcher/engine.rs`, which nothing outside the launcher may name
  (`meta/tests/docker_boundary.rs`, `meta/tests/launcher_boundary.rs`).
- **The launcher removes a stale daemon only when its owning launcher is confirmed gone or
  stopped**, or it came from the old `sh` wrapper, and it stops containers by ID.

## Shared crates (rust-common)

`clock`, `docker-client`, `service-kit`, `tracing-setup`, `testenv-core` and `repo-meta` come from
[leinardi/rust-common](https://github.com/leinardi/rust-common), a git dependency pinned by the
release tag (`tag`, with `version` the tag's `<major>.<minor>`) in the root `Cargo.toml`; each
member opts in with `<name>.workspace = true` and its own features. `make rust-pin-bump TAG=vX.Y.Z`
moves the pins and the line below, and checks that only rust-common moved in `Cargo.lock`.

The current pin is `v5.0.0`. <!-- rust-pin-current -->

- **Shared code lives in rust-common.** Never copy a shared crate's code back into this repository.
  A behaviour difference between projects is a parameter of the shared crate, never a fork here.
- **A fix to shared code lands in rust-common first**, then reaches this repository in a release,
  through `make rust-pin-bump`. The ledger in
  [`docs/internal/rust-port.md`](docs/internal/rust-port.md) is updated in the same change.
- **The crates at rust-common's boundary are rust-common's.** A pre-1.0 crate whose types cross a
  shared crate's API is taken through its re-export and never declared here:
  `service_kit::prometheus_client` (label sets are hand-written, as the derive names
  `::prometheus_client`), `service_kit::tokio_util`, `docker_client::bollard` and
  `testenv_core::bollard`. `meta/tests/rust_common_boundary.rs` names any second copy and the import
  to use.
- **Local iteration on a shared crate** uses an uncommitted
  `[patch."https://github.com/leinardi/rust-common"]` table in the root `Cargo.toml`, one
  `path = "../rust-common/crates/<name>"` line for every rust-common crate the workspace uses,
  directly or through another. It is never committed: CI cannot see the path.

Two settings differ from the other services' on purpose, with the reasons in the root `Cargo.toml`:
`unsafe_code = "deny"`, not `forbid`, and `panic = "abort"` in the release profile.

## Runtime requirements

The daemon **must** run with `privileged: true`, `cgroup: host`, `pid: host`, `userns_mode: host`,
and bind mounts for `/var/run/docker.sock`, `/sys → /host/sys` and `/dev`. That privileged set lives
in one place, `daemon_spec` (`src/launcher/spec.rs`); the Swarm service itself (`launch`) needs only
the Docker socket. `HOST_ROOT_PATH = "/host"` in `src/run.rs` is the inside-container view of the
host root, which cgroup paths are joined against. The DBus socket mount is optional and enables
reload handling: `/run/dbus/system_bus_socket:/var/run/dbus/system_bus_socket`, whose container side
must be under `/var/run/` because `dhi.io/static` has no `/var/run → /run` symlink.

## Conventions worth knowing

- Syscalls go through rustix; `libc` and `unsafe` are confined to `src/cgroup/bpf_sys.rs`.
- Log with `tracing` events (`key = value` fields, `error = %err` for an error). Blocking work runs
  under `logging::inherit`, so it logs where its caller does. Tests capture with
  `test_support::capture_logs`, never a global subscriber.
- Read the wall clock through the injected `Clock` (`clippy.toml` bans the direct reads). Register
  counters without `_total`, which prometheus-client appends.
- The version stamps (`src/version.rs`) are read at compile time from `SWARM_DEVICE_ACCESS_VERSION`,
  `_COMMIT` and `_DATE`; `make rust-build` and the tests build unstamped on purpose, and the
  Makefile says why the date is HEAD's commit date.
- The published docs are the user-facing source of truth: a changed flag, config key, label or mount
  changes its table (`docs/configuration.md`, `docs/labels.md`, `docs/deployment.md`) and the
  docker-compose snippets with it.
- Log messages, attribute keys and levels, error texts, exit codes, metric families and Engine
  requests are the 1.x contract. A difference that cannot be avoided gets a numbered Q entry in the
  Migrating from 1.x table (`docs/migration.md`) in the same commit; any other difference is a
  defect.
- Governed sources carry the Apache-2.0 header with the year of the file's first commit (the
  `check-license-headers` hook, `.license-headers.conf`). A Rust file reused from
  swarm-scheduler-exporter or swarm-rootless-docker adds the provenance comment of
  [`docs/internal/rust-port.md`](docs/internal/rust-port.md) below it, complete, and never the MIT
  block.
- The image's `dhi.io` bases are pinned by tag, not by digest, on purpose (the Dockerfile says why);
  the BuildKit frontend is pinned by digest. A new Rust release moves `rust-toolchain.toml`, the
  rust tag, `RUST_VERSION` and the `rust-std` digests together, by hand
  ([the steps](docs/internal/release.md#bumping-the-rust-toolchain)).

## GitHub conventions

- **Workflows:** `ci.yaml` (the gates, joined in `ci-result`; the reviewdog jobs only annotate),
  `integration.yaml` (the testenv suite against a real Docker) and `release.yaml` are described in
  [`docs/internal/release.md`](docs/internal/release.md), as is the weekly `scheduled-scan.yaml`.
- **Pins:** every action and reusable workflow is pinned by full commit SHA, with the version in a
  trailing comment; `ai-review.yaml` alone follows ai-code-review's `v1` tag. Trivy is never pinned.
- **Jobs:** every job sets `timeout-minutes` (a composite action cannot time out its own steps), and
  every checkout sets `persist-credentials: false`; the release's tag push passes the token to that
  one `git push`. A workflow's permissions are `contents: read`, widened only on the job that needs
  more. The job that publishes a release runs in the `release` environment and the Pages deploy in
  `github-pages`, both held to `master`.
- **Concurrency:** CI and `integration.yaml` cancel a pull request's older run; their other runs
  each get a group of their own, because GitHub keeps one pending run per group and the release gate
  needs CI on the exact commit. A warm-up uses `<name>-${{ github.ref }}`, never a static group. The
  one `release` group is never cancelled.
- **Caches:** the default branch is the only writer, because every pull request can restore its
  caches and the default branch cannot restore a pull request's. The pre-commit and Rust caches have
  one writing job each, on `master` only, and no test checks that. The `release` job restores none,
  and no image build uses a layer cache.
- **pre-commit** is the same version in CI, the warm-up and the `gha-pre-commit-reviewdog-actions`
  jobs. The last two take it from the defaults of the workflow and the actions they pin, and no test
  compares them: when a pin's bump changes that default, change CI's version with it.
- **Release:** the `build` job compiles with `contents: read` and no secret; the `release` job, the
  only one that can write, compiles nothing. svu is installed only when no version is given, so a
  version entered by hand releases even when GitHub's release downloads fail. A merged Dependabot
  `fix(deps)` releases a patch on its own when only Dependabot's work is unreleased.
- **Dependabot:** what ships uses `fix(deps)` (`docker`, the runtime base's tag, and `cargo`'s
  production group); everything else uses `chore(deps)`. A new ecosystem follows the others:
  monthly, a seven-day cooldown, the same labels, one group.
- **Issue and pull request templates:** keep the Step 1/2/3 structure. The pull request checklist
  always keeps the Conventional Commits and validation-matrix items.

## Project skills

Skills live in `.agents/skills/` (symlinked as `.claude/skills`). Load them before the work, not
after review:

- `trust-boundary` — before touching `src/config`, `src/policy`, label parsing or rule collection
  in `src/processor`, the CLI and `SIGHUP` reload path (`src/cli.rs`, `src/cli/settings.rs`,
  `src/run.rs`), `src/launcher`, the HTTP server (`src/server.rs`, `src/server/`),
  `deployments/docker/Dockerfile` or anything else under `deployments/**`, or `examples/**`.
- `adversarial-review` — for any review request ("review my diff", "is this ready to merge").

Check the reuse ledger in [`docs/internal/rust-port.md`](docs/internal/rust-port.md), and update its
row in the same commit, when a component reused from swarm-scheduler-exporter or
swarm-rootless-docker changes or an upstream fix is taken.

## Quality rules

No tool enforces these in full: a gate named in one covers only what the rule says it does.

- **Reuse before writing.** Check the workspace, the rust-common crates and the reuse ledger for an
  existing helper or component (`logging`, `processor::rules::is_mount_source`, the injected
  `Clock`, the backoff constants, the `Recorder` and its no-op form, `lexpath`, `text`,
  `test_support`) before adding one. A helper every project would want goes to rust-common, not
  here.
- **Fail closed.** An empty, unknown or malformed mode, config value or label denies or skips — it
  never falls back to wider device access.
- **Deletion smell.** Removing a user-visible surface (flag, key, label, metric, documented
  behavior) and flipping its test to assert absence needs a line in `README.md` or `docs/**` that
  retires it; a commit message is not enough.
- **Only `changes` decides a skip.** A CI job or suite is skipped only by gh-composite-actions'
  `ci-changes` with the base commit's `.github/ci-changes.rules`, never the copy under review.
  `meta/tests/ci_gates.rs` holds the wiring and that every tracked file has a rule, but cannot tell
  whether a rule is right: a path gets a `none` rule only when no skipped check (`rust`, `image`,
  `audit`, the integration suite) reads it, and a dependency input has `deps`.
- **Suppressions show their work.** A new `#[expect(...)]`, `# shellcheck disable=` or
  `# droast ignore=` explains why the fix does not apply here, not which rule fired; `#[expect]`
  carries it in `reason = "..."` and droast in `reason="..."`.

## Validation matrix

Run before considering an edit done. `make check` applies to every row.

| You edited | Run |
| --- | --- |
| `**/*.rs`, `clippy.toml`, `rustfmt.toml` | `make verify`, then `make check-stage` |
| `src/{daemon,processor,cgroup,launcher}/**`, `testenv/**` | also `make test-integration` (Docker); `SDA_IT_ENFORCE=1` only on a throwaway host |
| `tests/testdata/**` (the 1.x captures and fixtures) | `make verify`; they are frozen (docs/internal/rust-port.md, 1.x fixtures): never regenerate one by hand |
| a `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `deny.toml`, a rust-common `tag` bump | `make verify`, `make rust-deny`; both need the network. Never commit the `[patch]` table (*Shared crates*) |
| `deployments/docker/Dockerfile`, `droast.toml`, `.dockerignore` | `cargo test --locked -p meta --test dockerfiles --test toolchain` (droast runs in `make check`); gh-composite-actions' `check-pinned-bases` with `--tag-only dhi.io` on the Dockerfile; `make rust-release-dist`, then `make image-build-test`, and with QEMU `make image-build-test IMAGE_PLATFORM=linux/arm64 IMAGE_TEST_TIER=reduced`; `make docker-build` (all need a `dhi.io` login) |
| `.mk/rust-release.mk`, `.mk/image.mk`, `scripts/image-test.sh` | `make rust-release-dist`, then `make image-build-test` (pinned zig on PATH) and the arm64 run above, `cargo test --locked -p meta --test toolchain`; keep `docs/internal/release.md#what-ci-proves` true |
| `.trivyignore.yaml` | every entry scoped to paths or purls, with a statement and an `expired_at`; scan the prebuilt image with the latest Trivy as `trivy-gate` runs it (`--ignore-unfixed --severity HIGH,CRITICAL --ignorefile .trivyignore.yaml`) |
| `.license-headers.conf` | `pre-commit run check-license-headers --all-files --verbose` |
| `meta/**` | `make verify` |
| `.github/workflows/**`, `.github/dependabot.yml` | `pre-commit run actionlint --all-files`, `cargo test --locked -p meta`; reason through each trigger the workflow has (pull request, fork pull request, push, dispatch, schedule); for `release.yaml`, keep `docs/internal/release.md` in step and dispatch a dry run once CI passed on the commit; for `ci.yaml`'s `image` job, keep `docs/internal/release.md#what-ci-proves` true |
| `.github/ci-changes.rules` | `cargo test --locked -p meta --test ci_gates`; keep the skip rule above and `docs/internal/release.md#required-checks` true |
| `.pre-commit-config.yaml`, `Makefile`, `.mk/**` | `make check`, `cargo test --locked -p meta`, `make help` |
| `scripts/hooks/rustfmt-on-edit.sh` | no test covers it: run it once by editing a `.rs` file in Claude Code |
| `README.md`, `docs/**/*.md`, other Markdown | `pre-commit run markdownlint-cli2 --all-files` (relative links and fragments, prose wrapped at 100 columns; without `--all-files`, pre-commit hides unstaged edits from the hook) |
| `docs/**` (published pages), `zensical.toml`, `overrides/**`, `tools/docs/**` | also `make docs-build` (strict); `docs/internal/` is never published (`exclude_docs`) |
| `.agents/skills/**` | the Markdown row |

## Pull request reviews

[ai-code-review](https://github.com/leinardi/ai-code-review) reviews every pull request with Claude
(`.github/workflows/ai-review.yaml`, settings in `.ai-code-review.yaml`; the versions on `master`
count). The App `leinardi-ai-review-public` posts the results. It replaces CodeRabbit: do not comment
`@coderabbitai` any more.

- **It starts by itself** when a pull request is opened, marked ready or pushed to. Comment `/review`,
  with nothing else in the comment, to get a review again or after a failed one. Every review uses the
  maintainer's Claude plan, so push finished work, not every small step.
- **One comment is the summary**, edited after each round: the result, the open findings and a prompt
  with all of them. New findings on the diff also get inline comments. Older reviews are hidden.
- **Check each finding against the code.** Fix it, or answer in its conversation why it does not hold:
  the next round reads the answer. Conversations about fixed findings are resolved automatically.
- **The required check `ai-code-review (master)`** is green when nothing blocks the merge, yellow
  while there is no result, and red for blocking findings or a failed review; its text gives the
  reason.
- **Approvals:** the App approves the maintainer's pull requests when nothing blocks them. It never
  approves those of bots, such as Dependabot, or from forks: they get the comment, the check and,
  where something blocks, a request for changes, and the maintainer decides. A fork's pull request
  needs a `/review` from the maintainer for each commit.
- A push makes the approval outdated, and a pull request has to be up to date with `master`: update
  it once, right before the merge.

## Commit messages

All commits MUST be Conventional Commits 1.0.0 **with a scope**:
`<type>(<scope>)[!]: <description>`, optional blank-line body and footers. The `commit-msg` hook and
the `conventional-commits` CI job enforce the form. Types: `feat`, `fix`, `docs`, `test`,
`refactor`, `perf`, `build`, `ci`, `chore`, `style`, `revert`. Release notes list the merged pull
requests by title.

`svu` derives the release version from the commits since the last tag, so a wrong type ships a wrong
version, and nothing checks the type:

| Release | Commit | Example |
| --- | --- | --- |
| major | any type with `!` before the colon, or a `BREAKING CHANGE:` footer | `feat(config)!: drop the legacy key` |
| minor | `feat` | `feat(policy): add a device allowlist` |
| patch | `fix` | `fix(processor): skip dangling links` |
| none | everything else: `perf`, `refactor`, `build`, `ci`, `chore`, `docs`, `style`, `test`, `revert` | `perf(daemon): ...` |

The highest bump among the commits wins; with only "none" commits since the last tag, a release with
no version fails with "nothing to bump".

**Pick the type by whether the change should ship, not by what kind of change it is.** Anything that
changes the shipped binary or image and that users should receive is `fix` (or `feat`), even when it
is a performance improvement, a refactor or a revert of a shipped `feat` or `fix`. Use `perf`,
`refactor`, `style` and `revert` only when the commit is deliberately not meant to trigger a release
on its own. `svu` matches `feat`/`fix` anywhere in the subject (e.g. `prefix:` counts as `fix:`), so
avoid a word ending in `feat` or `fix` directly before a colon in other subjects. PRs land as merge
commits, so every commit counts, not just the PR title. See
[`docs/internal/release.md`](docs/internal/release.md#versioning).
