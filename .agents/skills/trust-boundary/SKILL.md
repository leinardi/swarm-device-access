---
name: trust-boundary
description: >
  Fail-closed checklist for swarm-device-access code that decides which devices a
  container may open, or what the daemon believes about its own configuration: mode
  and enum validation, untrusted labels, /dev-only rules, SIGHUP reload safety,
  image privilege and pinning, and the opt-in HTTP listeners. Use when editing
  src/config/**, src/policy/**, the label handling and rule collection in
  src/processor/**, the CLI and SIGHUP reload path (src/cli.rs, src/cli/settings.rs,
  src/run.rs), src/launcher/**, the HTTP server (src/server.rs, src/server/**),
  deployments/** (including the Dockerfile) or examples/**, before writing the
  change.
---

# Trust Boundary — swarm-device-access

A trust boundary is any place where something outside the daemon becomes something the daemon
believes: a Docker label becomes a device rule, a config file value or CLI flag becomes a mode or a
policy, a mount source becomes a major/minor pair in a cgroup program. Every item below exists
because the cheap version of that translation fails open when the input is empty, unknown, hostile,
or simply malformed. The daemon runs privileged in the host cgroup and PID namespaces, so a wrong
answer here is not a failed request; it is a container reading a raw disk.

No linter enforces the items below. The tests named under each one do.

## Invariants of the Rust code

The rules below are the 1.x rules (*Migrating from 1.x*, `docs/migration.md`, lists the only
intended differences). The Rust code reaches the kernel and the Engine directly, where the 1.x Go
libraries hid it, so these come on top. The `adversarial-review` skill has the first, second and
fourth in full.

- **No `unsafe` or `libc` outside `src/cgroup/bpf_sys.rs`.** Every other syscall (`openat2` with
  `RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS`, `fstat`, `readlinkat`, `pidfd_open`) goes through
  rustix; a hand-rolled syscall elsewhere is a way around the containment in §4.
- **The daemon cannot write to Docker.** It takes only the read-only `DockerApi` of `src/docker`
  (bollard behind rust-common's `docker-client`, `GET` only, the configured unix socket only, no
  `DOCKER_*` variable). The write calls exist only in `src/launcher/engine.rs`, which nothing
  outside the launcher names (`meta/tests/docker_boundary.rs`, `meta/tests/launcher_boundary.rs`).
- **No new capability, path or listener.** The launcher's daemon spec is pinned (§6), and the daemon
  opens no host path and no listener 1.x did not. `--debug-addr`/`debug-addr` with a non-empty value
  is refused at startup and on reload (Q2): there is no pprof server to bound.
- **Byte-identical BPF wrapper encoding.** The owned wrapper (`src/cgroup/owned.rs`) must regenerate
  byte for byte, as 1.x's did, or a program is not ours.
- **Fail closed stays fail closed.** Optional booleans and lists in the file schema keep "absent"
  apart from an explicit empty value; the strict loader refuses what yaml.v3's did in 1.x (explicit
  `null`, a quoted `"yes"` for a bool, merge keys, unknown keys, a second document). A `_` arm on a
  string or integer refuses; an enum match names every variant.

---

## 1. Fail closed on empty or unknown config and mode

A match on a config value must have a default that denies, not one that falls through to the most
permissive branch — and never a zero value that means "process everything".

`policy::Mode` names exactly the two modes, and `Global::new`, the only way to make a `Global`,
parses the mode (`parse_mode`) and validates the globs, so an empty or unknown mode cannot reach
`Global::enabled`. That function processes a container in `Mode::OptIn` only when
`swarm-device-access.enable` is `true`, and in `Mode::All` unless it is `false`. The config store
has no zero value either: `config::new_store` takes the validated startup `Runtime`. Startup
validation refuses both values already; the type is the second lock, for a new construction path
that skips it. Covered by `policy::tests::enabled` and
`policy::tests::global_rejects_an_empty_or_unknown_mode`.

- [ ] Every new mode-like value parses into an enum whose constructor is the only way to make
      one, and any string or integer match on it refuses in its `_` arm.
- [ ] A test asserts the empty value and an unknown value are both refused.

## 2. Validate every enum-like config value at load

A string in YAML or on the command line is not an enum. If a value is compared anywhere against a
fixed set, it must be rejected at load time, naming the key and the bad value.

At startup `run` (`src/run.rs`) merges the file into the flags (`Settings::merge`,
`src/cli/settings.rs`) and calls `Settings::validate`, which runs `config::validate_enums`
(log-format, log-level, policy-mode) and the policy check, globs included, on the effective values,
and exits `1` with `invalid config: …` on failure. `config::load_file` (`src/config/mod.rs`) is
strict: it checks every known key's exact YAML shape against `KEYS` (`src/config/yaml.rs`, following
aliases), refuses merge keys, unknown keys and a second document, and validates the enums; any
failure exits `1` with `config file error: …`. Covered by `policy::tests::global_validate`,
`policy::tests::validate_globs_cases`, `policy::glob::tests`, `config::tests::load_file_*`,
`config::tests::validate_enums_cases` and `tests/config_loader.rs`.

- [ ] A new enum-like key or flag is checked in `Settings::validate` (or an equivalent load-time
      check) with a table test covering an unknown value, and parses into a type whose
      constructor is the only way to make one.
- [ ] The error names the key, so an operator can fix it without reading the code.
- [ ] A new file key gets an entry in `KEYS` (`src/config/yaml.rs`), so an explicit `null` or a
      wrong type is rejected instead of decoding as "not set".

## 3. Labels are untrusted input

Anyone who can `docker service create` or `docker run` sets `swarm-device-access.*` labels: treat
every label as attacker-controlled. The container's own labels are the **only** label input:
`compute_desired` (`src/processor/reconcile.rs`) parses `Config.Labels` from the container inspect
and nothing else. Swarm service labels (`deploy.labels:`) are ignored, and the processor never
inspects a service or the node, so a decision cannot depend on which node runs the daemon or on
whether a service inspect happened to succeed.

- `policy::Container::parse` rejects a non-boolean `enable` and any malformed glob in
  `device-allow` or `device-deny`, naming the label. The processor then gives the container the
  **empty desired set** (warns, records `invalid_labels`, revokes any earlier grant) rather than
  falling back to the global policy — a typo in a narrowing label must never widen access to
  "whatever the global allows", nor keep what an earlier, valid label granted.
- Labels can only narrow: `Global::device_allowed` is `!denied && authorized`, where `denied`
  checks the global and the container deny and `authorized` the global and the container allow.
  **Deny wins over allow**, and a per-container allow can never re-admit a path the global allow
  excludes.
- An empty or all-whitespace `device-allow` label means "inherit the global allow set", not "allow
  nothing" — that is documented in the label table of `docs/labels.md`; keep it that way or change
  both.

Covered by `policy::tests::parse_container`, `policy::tests::device_allowed`,
`policy::tests::explicitly_allowed`, `reconcile_ignores_service_level_labels` and
`reconcile_warns_on_unknown_container_label` (`src/processor/reconcile/tests.rs`).

- [ ] New label parsing returns an error on malformed input, and the caller applies the empty
      desired set.
- [ ] A new label can only narrow; a test proves deny still beats allow with it set.
- [ ] Unknown `swarm-device-access.*` keys on the container keep being reported
      (`policy::unknown_labels`, warned by the processor), not silently accepted.
- [ ] No second label source (service, node, stack) is added back: a label that only some nodes
      can read, or that disappears when an API call fails, turns a lost narrowing label into wider
      access.

## 4. Only `/dev` mount sources become rules

`collect_container_rules` (`src/processor/rules.rs`) passes a mount to `collect_mount_rules` only
when it is a bind mount (`is_device_mount`) whose `Source` is `/dev` or under `/dev/`
(`is_mount_source`). From there every name (the source, each walked entry, each symlink) goes
through one `evaluate_candidate` on file descriptors, never re-walked paths:

- a lexical gate: the name must be clean and under `/dev`, so `/dev/../etc/x` is skipped
  (`outside_dev`);
- `openat2` beneath a `/dev` descriptor with `RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS` (the `DevFs`
  seam in `src/processor/devfs.rs`): no symlink step can leave `/dev`. An absolute link back into
  `/dev` is followed by hand, bounded to 40 hops; any other escape is skipped (a warning only when
  an explicit allow glob names it, as for a dangling name; the skip itself never depends on the
  log level). The daemon refuses to start without `openat2` (`devfs::probe_openat2`);
- `fstat` on that descriptor gives the device number, and sysfs `DEVNAME` gives the canonical name,
  so a node planted under `/dev/shm` is judged as the device it is;
- `denied` is checked on the alias, the resolved and the canonical name, `authorized` on the
  canonical and the resolved name; candidates are aggregated per device across all mounts, and one
  deny vote suppresses the device.

A dangling name found while walking is skipped. Everything that leaves the set unknown is an entry
in `MountResult::errs` and gives the container the empty desired set (reason
`incomplete_device_set`) until a retry succeeds: a missing mount source, an identity that cannot be
established for a candidate policy would otherwise grant, any walk error, and a directory mount over
`MAX_MOUNT_ENTRIES`. A partly known set is never applied. Covered by the tests of
`src/processor/rules/tests.rs` (`evaluate_identity_judges_every_name`, `collect_*`),
`src/processor/reconcile/tests.rs` (`compute_desired_empties_*`, `reconcile_*_sets_empty_set`) and
`src/processor/devfs/tests.rs` (`real_dev_fs_openat2_containment`).

- [ ] No new code path turns a non-`/dev` source into a rule.
- [ ] A new resolution step goes through `evaluate_candidate`; it skips a name that names nothing
      under `/dev`, and anything it cannot establish is an error that yields the empty desired
      set — never a fallback to path-only policy and never a silent skip.
- [ ] Policy keeps judging the canonical identity: deny on every name, allow on the canonical and
      resolved names. An alias-level deny is only a reconciliation-time veto (a container can hide
      the alias between passes); the durable boundary is a glob on the canonical name.

## 5. Hot reload never widens access on a parse error

On `SIGHUP`, `Reloader::reload` (`src/cli/settings.rs`) re-reads the file and recomputes every
setting with the pure `Settings::merge(defaults, cli_set, file)` from the flag snapshot taken right
after parsing, so a key removed from the file falls back to the command line or the default.
Validation (`Settings::validate`: enums, policy, and Q2's empty `debug-addr`) and the dry-run rule
(a reload may turn `dry-run` off, never on) run before anything is applied; any failure is logged as
`config reload rejected; keeping previous config` and leaves the store, the logger and the in-force
settings untouched. On success the logger is reconfigured and `Processor::publish_and_reconcile`,
the store's one publisher (`meta/tests/single_publisher.rs`), swaps the whole `config::Runtime`
(policy and `dry-run`) atomically and reconciles every running container. Restart-only settings
changed in the file are logged and ignored (`Settings::cold_changes`). Covered by the `reload_*` and
`merge_settings_*` tests (`src/cli/settings/tests.rs`).

- [ ] Every new setting goes through `Settings::merge`, is checked in `Settings::validate`, and a
      failure returns before the logger is reconfigured or anything is published.
- [ ] A reload that fails leaves the previous policy and `dry-run` in force — never a zero value,
      never a partially merged one.
- [ ] A new restart-only setting is added to `Settings::cold_changes`.

## 6. Least privilege in the image and the deployment

The daemon has to be privileged: it attaches BPF programs to other containers' cgroups and stats
host device nodes. So the rule is not "unprivileged" but "no more than the documented set".

The single source of truth for that set is `daemon_spec` (`src/launcher/spec.rs`), and
`docs/deployment.md` documents it. The Swarm service in the Compose snippet of
`docs/getting-started.md`, `deployments/docker/docker-compose.yaml` and `examples/**` runs the image
as an unprivileged `launch` task with only the Docker socket. The launcher creates the daemon with
`Privileged`, host cgroup, PID and user namespaces, network `none`, `AutoRemove`, and exactly three
bind `Mounts`: the Docker socket, `/sys:/host/sys` and `/dev:/dev`. `Mounts`, never `Binds`: a
missing source must fail the create, not make Docker create an empty directory on the host. The
extras are opt-in launch flags: `--dbus` (without it the daemon degrades to a startup warning),
`--config-dir` (read-only) and `--host-network`.

`daemon_spec_fields` (`src/launcher/spec/tests.rs`) pins the whole host config and
`daemon_spec_body_matches_go` the JSON of the create body (bollard encodes the same fields again for
the wire, Q16), so a new mount or flag shows up as a test change. The launcher's own inputs are
checked too: `--config-dir` and `--host-docker-socket` must be absolute, clean paths, and it removes
a `swarm-device-access` container only when its owning launcher is confirmed gone or stopped, or it
came from the old `sh` wrapper — never on a transient error, and never a foreign container.

- [ ] No new capability, namespace flag or host bind mount beyond the documented set, in
  `daemon_spec`, the Dockerfile, `deployments/**`, `examples/**` or the docs — and if one is truly
  needed, `docs/deployment.md` and the `AGENTS.md` runtime requirements change in the same commit.
- [ ] The DBus mount is never made mandatory (`--dbus` stays off by default).
- [ ] The image stays a static binary on `dhi.io/static` with `USER 0` and nothing else, and nothing
      secret is baked into a layer. Its pins and stages are in
      [`release-and-image.md`](../adversarial-review/references/release-and-image.md).

## 7. Listeners are opt-in and bounded before the first byte

The daemon serves HTTP only when told to: `--metrics-addr` (metrics, `/healthz`, `/readyz`) is empty
by default, there is no debug listener (Q2), and the launcher's daemon has network `none` unless
`--host-network` is set. Whatever listens is reachable by anything on that network, so the server
(`src/server.rs`, on service-kit's `http`) bounds every connection from the accept: 5 s to read the
request head (`HEADER_READ_TIMEOUT`), a 30 s write stall (`WRITE_STALL_TIMEOUT`) and a 5 s drain.
The handlers read no request body and take no input that becomes a decision.

- [ ] A new listener is off by default, named by its own address flag, and documented with it.
- [ ] Every connection stays bounded from the accept on, before the first byte is read; a handler
      that reads a body caps it before the first read.
- [ ] Nothing served changes what the daemon grants: no endpoint takes a mode, a label or a path.

---

## Two rules that outrank convenience

- **Never grant a device that is not backed by a `/dev` mount and the allow/deny policy.** No
  shortcut — a "grant everything under the mount", a retry that skips the policy check, a dry-run
  path that writes anyway — is worth a container opening a device nobody allowed.
- **Never log or export a secret value.** Labels, mount paths and device numbers are not secrets;
  a change that starts reading one (registry credentials, a token in a label) must keep it out of
  logs, metrics labels and error strings.

## Verify

After the change, run the tests named in each section you touched
(`cargo test --locked --lib <module>::tests`), then the rows of `AGENTS.md`'s *Validation matrix*
that apply.
