# Release, image and CI rules — swarm-device-access

Read this for a change to the workflows, the release, the Dockerfile, the build scripts and make
fragments, or the meta-tests that guard them.
[`docs/internal/release.md`](../../../../docs/internal/release.md) explains the design; a change to
`release.yaml` or `ci.yaml`'s `image` job must leave it true, its "What CI proves" above all.

## The release

`meta/tests/release.rs` enforces the first three; a change to its parameters, or a step it cannot
read, needs the same look.

- **The build has no access, and the access has no build.** The release compiles its binaries only
  in the `build` job: `contents: read`, no `release` environment, no secret, no registry login, and
  a cache only that job writes. The `release` job compiles nothing (no cargo, zig, npm or make, no
  image target but `prebuilt`) and restores no Actions cache, since any job on `master` can write
  one: `setup-qemu-action` and `setup-buildx-action` restore one unless `cache-image` and
  `cache-binary` are `false`. Anything that gives the first access, or the second a build, is
  **critical**.
- **A binary is taken only when it is proven.** The `release` job takes a built binary only from a
  `build` that succeeded, by the attempt that built it and the sha256 it recorded, and only for a
  platform `release-mode` asks to rebuild: a published binary wins. Its condition names no result of
  `build`, so a recovery that rebuilds nothing survives a failed one.
- **Conditions and order.** Every job after the skippable `dependabot` job writes out its condition,
  since the implicit `success()` is false on a dispatch. The wait for the audit comes before the
  last look at the remote's tags, and both before the first step that publishes. A change that
  breaks one of these is a finding.
- **Trivy is never pinned**, and an entry in `.trivyignore.yaml` is scoped to paths or purls, with a
  statement and an `expired_at`.

## The image

- The BuildKit frontend is pinned by digest, and the `dhi.io` bases by literal tag, deliberately
  (dhi.io republishes its tags to ship security fixes): a finding that asks for a digest there is
  wrong. No base reference holds a variable or `latest`. Each release records the base digest it
  shipped.
- The rust tag names the exact release of `rust-toolchain.toml`, and every zig, cargo-zigbuild and
  rust-std download is checked by the sha256 the Makefile records.
- `prebuilt`, the target CI tests and the release ships, copies the release asset from the `dist`
  build context, byte for byte. It shares one `base` stage with the default target, `runtime`, which
  compiles the binary itself.
- `.dockerignore` keeps the agent tooling, docs and tests out of the build context.
- Nothing secret is baked into a layer: build args and `COPY` sources are not a secret store.

`meta/tests/dockerfiles.rs` and `meta/tests/toolchain.rs` pin the frontend, the stages and the
versions.

## CI

- **Skips.** A CI skip is decided only by gh-composite-actions' `ci-changes` with the base's
  `.github/ci-changes.rules`, on an explicit `code=false` (or `deps=false` for `audit`), and
  `ci-result` never checks out the commit, can never be skipped and judges only with the `ci-result`
  action. Anything else is a finding (`meta/tests/ci_gates.rs` refuses most of it).
- **Rules no test can judge.** A dependency input without `deps` in the rules, or a path under a
  `none` rule that can affect a check the rules skip (`rust`, `image`, `audit` or the integration
  suite), is a finding: `ci_gates.rs` passes when `src/*` itself becomes `none`. The first match
  wins, so the dependency inputs come first.
- **Not covered by any test here:** an action or reusable workflow not pinned by commit SHA
  (`ai-review.yaml`'s `v1` is meant), a job without `timeout-minutes`, a checkout without
  `persist-credentials: false`, a wider permission than the job needs, a Rust or pre-commit cache
  saved off `master`, and a pre-commit version that differs between CI and the warm-up (AGENTS.md,
  GitHub conventions).
