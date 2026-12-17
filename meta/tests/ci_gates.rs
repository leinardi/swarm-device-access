/*
 * Copyright 2026 Roberto Leinardi.
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     https://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

//! Every CI gate is required: each job of ci.yaml that is a gate rather than an annotation is
//! needed by `ci-result`, the one required check, and `pre-commit-all` skips only the hooks a
//! needed job runs instead. Ported from this project's Go
//! meta-test `test/toolchain/ci_test.go`; the checks are `repo_meta::ci`'s, extracted from this
//! file, with this workflow's jobs.
//!
//! The docs-only skip is this repository's own: `scripts/ci-changes.sh` is run on scratch
//! repositories with real merge commits, ci.yaml's ci-result step as written on every kind of result, and
//! the wiring of both workflows is read from their YAML, each with a negative control.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

use repo_meta::ci::CiGates;
use repo_meta::scratch::ScratchRepo;
use repo_meta::yaml::{self, Value};
use repo_meta::{report, strings};
use testenv_core::gitenv;

const CI_WORKFLOW: &str = ".github/workflows/ci.yaml";
const PRE_COMMIT_CONFIG: &str = ".pre-commit-config.yaml";

/// `ci-result`, the one required check, needs every gate; the jobs that only post review
/// comments on a pull request are not gates, because `pre-commit-all` runs the same hooks on
/// every file. For each hook `pre-commit-all` may skip, the ci.yaml job that runs it instead: a
/// skip is only safe when that job exists and `ci-result` needs it.
const GATES: CiGates<'static> = CiGates {
    result_job: "ci-result",
    pre_commit_job: "pre-commit-all",
    annotate_only: &[
        "actionlint",
        "pre-commit-hooks",
        "markdownlint",
        "shellcheck",
        "yamllint",
    ],
    skipped_hook_runners: &[("cargo-test", "rust"), ("cargo-deny", "audit")],
};

fn parse(file: &str, content: &str) -> Value {
    yaml::parse(file, content).unwrap_or_else(|problem| panic!("{problem}"))
}

fn read_yaml(file: &str) -> Value {
    parse(file, &meta::repo().read(file))
}

fn hooks(file: &str, document: &Value) -> Vec<(String, Value)> {
    yaml::pre_commit_hooks(file, document).unwrap_or_else(|problem| panic!("{problem}"))
}

/// Go: `TestCIGatesAreRequired`. Every job of ci.yaml that is a gate rather than an annotation
/// is needed by `ci-result`, so a new gate (the rust job included) cannot fail without failing
/// the pull request.
#[test]
fn ci_gates_are_required() {
    let problems = GATES.result_problems(&yaml::jobs(&read_yaml(CI_WORKFLOW)));
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// Go: `TestPreCommitAllSkipsOnlyHooksRunElsewhere`. `pre-commit-all` runs every hook on every
/// file except the ones in its `SKIP` list, and each of those must be a hook of the pre-commit
/// configuration run by a job `ci-result` needs; a job that skips nothing is a problem, on which
/// the check would pass having read nothing.
#[test]
fn pre_commit_all_skips_only_hooks_run_elsewhere() {
    let jobs = yaml::jobs(&read_yaml(CI_WORKFLOW));
    let hooks = hooks(PRE_COMMIT_CONFIG, &read_yaml(PRE_COMMIT_CONFIG));
    let problems = GATES.skip_problems(&jobs, &hooks);
    assert!(problems.is_empty(), "{}", report(&problems));
}

/// Go: `TestCIStructureRules`, the negative control of the two checks above.
#[test]
fn ci_structure_rules() {
    let jobs = yaml::jobs(&parse(
        "ci.yaml",
        "jobs:
  pre-commit-all:
    steps:
      - env:
          SKIP: cargo-test,cargo-clippy,unknown-hook
  rust:
    steps: []
  test:
    steps: []
  markdownlint:
    steps: []
  ci-result:
    needs: [pre-commit-all, test]
",
    ));
    let hooks = hooks(
        "hooks.yaml",
        &parse(
            "hooks.yaml",
            "repos:\n  - repo: local\n    hooks:\n      - id: cargo-test\n      - id: cargo-clippy\n",
        ),
    );

    // rust is a gate ci-result does not need; markdownlint only annotates.
    assert_eq!(
        strings(&GATES.result_problems(&jobs)),
        ["ci-result does not need the rust job"]
    );

    // cargo-test is run by rust, which ci-result does not need; cargo-clippy is run by no
    // dedicated job; unknown-hook is not a hook at all.
    assert_eq!(
        strings(&GATES.skip_problems(&jobs, &hooks)),
        [
            "pre-commit-all skips cargo-test, run by the rust job, which ci-result does not need",
            "pre-commit-all skips cargo-clippy, which no dedicated job is recorded to run",
            "pre-commit-all skips unknown-hook, which is no hook",
        ]
    );

    let without_pre_commit = yaml::jobs(&parse("ci.yaml", "jobs:\n  ci-result:\n    needs: []\n"));
    assert_eq!(
        strings(&GATES.skip_problems(&without_pre_commit, &hooks)),
        ["the CI workflow has no pre-commit-all job"]
    );
    let skips_nothing = yaml::jobs(&parse(
        "ci.yaml",
        "jobs:\n  pre-commit-all:\n    steps: []\n  ci-result:\n    needs: [pre-commit-all]\n",
    ));
    assert_eq!(
        strings(&GATES.skip_problems(&skips_nothing, &hooks)),
        ["pre-commit-all skips nothing; the check would pass on nothing"]
    );
    let without_result = yaml::jobs(&parse("ci.yaml", "jobs:\n  test:\n    steps: []\n"));
    assert_eq!(
        strings(&GATES.result_problems(&without_result)),
        ["the CI workflow has no ci-result job"]
    );
}

// --- The docs-only skip: scripts/ci-changes.sh decides, ci.yaml's ci-result step accepts. ---

const INTEGRATION_WORKFLOW: &str = ".github/workflows/integration.yaml";

/// The condition `rust` and `image` run on: everything but a pull request whose changes job wrote
/// exactly `code=false`, so a missing or malformed output runs them.
const CI_RUN_IF: &str = "${{ !cancelled() && (github.event_name != 'pull_request' || needs.changes.outputs.code != 'false') }}";

/// The condition `audit` runs on: every run but one whose changes job wrote exactly `deps=false`,
/// and also when the changes job failed.
const AUDIT_RUN_IF: &str = "${{ !cancelled() && needs.changes.outputs.deps != 'false' }}";

/// The condition every suite step of integration.yaml after its changes step runs on.
const SUITE_RUN_IF: &str = "env.FROM_FORK != 'true' && (github.event_name != 'pull_request' || steps.changes.outputs.code != 'false')";

/// The docs-only notice of integration.yaml: the exact inverse of [`SUITE_RUN_IF`] for a
/// same-repository pull request.
const DOCS_NOTICE_IF: &str = "env.FROM_FORK != 'true' && github.event_name == 'pull_request' && steps.changes.outputs.code == 'false'";

/// The fork notice of integration.yaml, unchanged.
const FORK_NOTICE_IF: &str = "env.FROM_FORK == 'true'";

/// What a script printed, each stream on its own, and whether it succeeded.
struct Run {
    success: bool,
    stdout: String,
    stderr: String,
}

/// Runs one of the repository's scripts in `dir`, with `env` and `stdin`, isolated from the
/// git environment of a commit hook. Unlike `ScratchRepo::run`, which merges the streams, it
/// keeps stdout and stderr apart, so a test can tell where a warning went.
#[expect(
    clippy::disallowed_methods,
    reason = "the meta-test runs the CI scripts it checks; the ban is for the service"
)]
fn run_script(dir: &Path, script: &str, args: &[&str], env: &[(&str, &str)], stdin: &str) -> Run {
    let program = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(script);
    let mut command = std::process::Command::new(&program);
    command
        .args(args)
        .current_dir(dir)
        .env_remove("EVENT")
        .env_remove("CODE")
        .env_remove("DEPS")
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = gitenv::isolate(&mut command)
        .spawn()
        .unwrap_or_else(|error| panic!("run {script}: {error}"));
    child
        .stdin
        .take()
        .unwrap_or_else(|| panic!("{script}: no piped stdin"))
        .write_all(stdin.as_bytes())
        .unwrap_or_else(|error| panic!("write the input of {script}: {error}"));
    let output = child
        .wait_with_output()
        .unwrap_or_else(|error| panic!("wait for {script}: {error}"));
    Run {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// git's standard output in `dir`, isolated; panics when git fails.
#[expect(
    clippy::disallowed_methods,
    reason = "the meta-test reads the SHAs of the scratch repositories it builds"
)]
fn git_output(dir: &Path, args: &[&str]) -> String {
    let output = gitenv::isolate(
        std::process::Command::new("git")
            .args(args)
            .current_dir(dir),
    )
    .output()
    .unwrap_or_else(|error| panic!("run git {args:?}: {error}"));
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The SHA of `rev` in `scratch`.
fn rev_parse(scratch: &ScratchRepo, rev: &str) -> String {
    git_output(scratch.path(), &["rev-parse", rev])
        .trim()
        .to_owned()
}

/// A scratch repository whose `main` has a base commit (a source file, a manifest and a README),
/// then a `--no-ff` merge of a `pr` branch on which `change` ran; and the `pr` branch's head.
fn pr_merge(change: impl FnOnce(&ScratchRepo)) -> (ScratchRepo, String) {
    let scratch = ScratchRepo::new();
    scratch.write("src/a.rs", "fn main() {}\n");
    scratch.write("Cargo.toml", "[package]\n");
    scratch.write("README.md", "# readme\n");
    scratch.git(&["add", "-A"]);
    scratch.git(&["commit", "-q", "-m", "base"]);
    scratch.git(&["switch", "-q", "-c", "pr"]);
    change(&scratch);
    scratch.git(&["add", "-A"]);
    scratch.git(&["commit", "-q", "-m", "change"]);
    let head = rev_parse(&scratch, "HEAD");
    scratch.git(&["switch", "-q", "main"]);
    scratch.git(&["merge", "-q", "--no-ff", "-m", "merge", "pr"]);
    (scratch, head)
}

/// The line an earlier step wrote to the output file, which ci-changes.sh must keep.
const EARLIER: &str = "earlier=kept\n";

/// Runs ci-changes.sh in `dir`, with its output file outside the work tree, and returns the run
/// and the lines it appended, checking that the earlier line was kept.
fn changes(dir: &Path, event: &str, head: &str) -> (Run, String) {
    let output = dir.join(".git").join("ci-output");
    std::fs::write(&output, EARLIER).unwrap_or_else(|error| panic!("write the output: {error}"));
    let path = output
        .to_str()
        .unwrap_or_else(|| panic!("{} is not UTF-8", output.display()));
    let run = run_script(dir, "scripts/ci-changes.sh", &[event, path, head], &[], "");
    let written =
        std::fs::read_to_string(&output).unwrap_or_else(|error| panic!("read the output: {error}"));
    let appended = written
        .strip_prefix(EARLIER)
        .unwrap_or_else(|| panic!("the earlier output line was lost: {written:?}"))
        .to_owned();
    (run, appended)
}

fn decision(code: bool, deps: bool) -> String {
    format!("code={code}\ndeps={deps}\n")
}

/// A change made on the pull request's branch.
type Change = fn(&ScratchRepo);

/// One classifier case: its name, the change, and the expected `code` and `deps`.
type ChangeCase = (&'static str, Change, bool, bool);

/// The classifier's cases: documentation only, each kind of gate and dependency input, wherever it
/// is, and the paths that would split or fool a line-based reader.
#[expect(
    clippy::too_many_lines,
    reason = "a table of data, one row per case: splitting it would only scatter the cases"
)]
fn classifier_cases() -> [ChangeCase; 17] {
    [
        (
            "docs only",
            |repo| {
                repo.write("docs/a.md", "a\n");
                repo.write("docs/assets/x.svg", "<svg/>\n");
                repo.write("overrides/main.html", "x\n");
                repo.write("tools/docs/uv.lock", "x\n");
                repo.write("zensical.toml", "x\n");
                repo.write(".agents/skills/x/SKILL.md", "x\n");
                repo.write(".serena/project.yml", "x\n");
                repo.write(".coderabbit.yaml", "x\n");
                repo.write("LICENSE", "x\n");
            },
            false,
            false,
        ),
        (
            "docs and one .rs",
            |repo| {
                repo.write("docs/a.md", "a\n");
                repo.write("src/b.rs", "\n");
            },
            true,
            false,
        ),
        (
            "a .rs under docs",
            |repo| repo.write("docs/example.rs", "fn example() {}\n"),
            true,
            false,
        ),
        (
            "a script under docs",
            |repo| repo.write("docs/x.sh", "true\n"),
            true,
            false,
        ),
        (
            "a manifest under tools/docs",
            |repo| repo.write("tools/docs/Cargo.toml", "x\n"),
            true,
            true,
        ),
        (
            "a docs file of an unknown kind",
            |repo| repo.write("docs/x.py", "x\n"),
            true,
            true,
        ),
        (
            "a move from src into docs",
            |repo| {
                repo.write("docs/index.md", "x\n");
                repo.git(&["mv", "src/a.rs", "docs/a.md"]);
            },
            true,
            false,
        ),
        (
            "a path with a space",
            |repo| repo.write("docs/a b.md", "a\n"),
            false,
            false,
        ),
        (
            "a path with a space, in src",
            |repo| repo.write("src/a b.txt", "a\n"),
            true,
            false,
        ),
        (
            "a path with a newline",
            |repo| repo.write("docs/a\nb.md", "a\n"),
            false,
            false,
        ),
        (
            "the lockfile only",
            |repo| repo.write("Cargo.lock", "x\n"),
            true,
            true,
        ),
        (
            "a member manifest",
            |repo| repo.write("testenv/Cargo.toml", "x\n"),
            true,
            true,
        ),
        (
            "the Makefile only",
            |repo| repo.write("Makefile", "x\n"),
            true,
            true,
        ),
        (
            "the make-common bootstrap only",
            |repo| {
                repo.write("scripts/bootstrap-mk-common.sh", "x\n");
            },
            true,
            true,
        ),
        (
            "Claude Code settings",
            |repo| repo.write(".claude/settings.json", "{}\n"),
            true,
            false,
        ),
        (
            "a markdown file in the tests",
            |repo| repo.write("tests/testdata/x.md", "x\n"),
            true,
            false,
        ),
        (
            "an unknown path",
            |repo| repo.write("something.txt", "x\n"),
            true,
            true,
        ),
    ]
}

/// The classifier, on the merge commit of a pull request: `code=false` only when every path is
/// documentation, a dependency input sets both, and a move is seen from both ends.
#[test]
fn ci_changes_classifies_the_merge_commit() {
    for (name, change, code, deps) in classifier_cases() {
        let (scratch, head) = pr_merge(change);
        let (run, appended) = changes(scratch.path(), "pull_request", &head);
        assert!(run.success, "{name}: {}{}", run.stdout, run.stderr);
        assert_eq!(appended, decision(code, deps), "{name}: {}", run.stdout);
        assert!(!run.stdout.contains("::warning"), "{name}: {}", run.stdout);
        assert!(run.stderr.is_empty(), "{name}: {}", run.stderr);
    }
}

/// Every case where the script cannot prove what the pull request changed runs everything, says
/// so in a warning on stdout (never stderr, never the output file) and exits 0; so does any event
/// but a pull request, without the warning.
#[test]
fn ci_changes_falls_back_to_running_everything() {
    let docs = |repo: &ScratchRepo| repo.write("docs/a.md", "a\n");

    // A linear history ending in a docs-only commit: HEAD^1 exists, but HEAD is no merge.
    let linear = ScratchRepo::new();
    linear.write("src/a.rs", "fn main() {}\n");
    linear.git(&["add", "-A"]);
    linear.git(&["commit", "-q", "-m", "base"]);
    linear.write("src/b.rs", "\n");
    linear.git(&["add", "-A"]);
    linear.git(&["commit", "-q", "-m", "code"]);
    docs(&linear);
    linear.git(&["add", "-A"]);
    linear.git(&["commit", "-q", "-m", "docs"]);
    let linear_head = rev_parse(&linear, "HEAD");

    let (merged, head) = pr_merge(docs);
    let base = rev_parse(&merged, "HEAD^1");

    // A shallow clone of that merge: its parents are not there.
    let shallow_parent = ScratchRepo::new();
    let source = format!("file://{}", merged.path().display());
    git_output(
        shallow_parent.path(),
        &["clone", "-q", "--depth", "1", &source, "clone"],
    );
    let shallow = shallow_parent.path().join("clone");

    let cases: [(&str, &Path, &str, &str); 4] = [
        (
            "a linear history",
            linear.path(),
            &linear_head,
            "not a merge commit",
        ),
        (
            "a second parent that is not the head",
            merged.path(),
            &base,
            "is not the pull request head",
        ),
        ("no head SHA", merged.path(), "", "no pull request head SHA"),
        ("a shallow clone", &shallow, &head, "not a merge commit"),
    ];
    for (name, dir, head, reason) in cases {
        let (run, appended) = changes(dir, "pull_request", head);
        assert!(run.success, "{name}: {}{}", run.stdout, run.stderr);
        assert_eq!(appended, decision(true, true), "{name}");
        assert!(
            run.stdout.contains("::warning::") && run.stdout.contains(reason),
            "{name}: {}",
            run.stdout
        );
        assert!(run.stderr.is_empty(), "{name}: {}", run.stderr);
    }

    for event in ["push", "workflow_dispatch"] {
        let (run, appended) = changes(merged.path(), event, "");
        assert!(run.success, "{event}: {}{}", run.stdout, run.stderr);
        assert_eq!(appended, decision(true, false), "{event}");
        assert!(!run.stdout.contains("::warning"), "{event}: {}", run.stdout);
    }

    // The control of the cases above: the same merge with its real head is a docs-only change.
    let (run, appended) = changes(merged.path(), "pull_request", &head);
    assert!(run.success, "{}{}", run.stdout, run.stderr);
    assert_eq!(appended, decision(false, false));
}

/// Runs a workflow step's `run` text with bash in `dir`, with `env`, isolated from a commit
/// hook's git environment; each stream kept apart.
#[expect(
    clippy::disallowed_methods,
    reason = "the meta-test runs the workflow step it checks; the ban is for the service"
)]
fn run_step(dir: &Path, run: &str, env: &[(&str, &str)]) -> Run {
    let output = gitenv::isolate(
        std::process::Command::new("bash")
            .args(["-c", run])
            .current_dir(dir)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .envs(env.iter().copied()),
    )
    .output()
    .unwrap_or_else(|error| panic!("run the step: {error}"));
    Run {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// A classifier stub that writes one fixed decision, whatever changed.
fn stub_classifier(code: bool) -> String {
    format!("#!/usr/bin/env bash\nprintf 'code={code}\\ndeps={code}\\n' >>\"$2\"\n")
}

/// ci.yaml's changes step, run as written: on a pull request the base branch's classifier
/// decides, whatever the copy under review says, and a base without one writes nothing, so every
/// job runs.
#[test]
fn the_changes_step_decides_with_the_base_classifier() {
    let workflow = read_yaml(CI_WORKFLOW);
    let step = steps(&workflow, "changes")
        .iter()
        .find(|step| text(step, "id") == "changes")
        .unwrap_or_else(|| panic!("ci.yaml has no changes step"));
    let run = text(step, "run");

    // base: the classifier (or none); the pull request: a classifier that says the opposite.
    let decide = |base: Option<String>| {
        let scratch = ScratchRepo::new();
        scratch.write("README.md", "# readme\n");
        if let Some(classifier) = &base {
            scratch.write("scripts/ci-changes.sh", classifier);
        }
        scratch.git(&["add", "-A"]);
        scratch.git(&["commit", "-q", "-m", "base"]);
        let base_sha = rev_parse(&scratch, "HEAD");
        scratch.git(&["switch", "-q", "-c", "pr"]);
        // The copy under review always claims documentation alone.
        scratch.write(
            "scripts/ci-changes.sh",
            &format!("{}# the copy under review\n", stub_classifier(false)),
        );
        scratch.git(&["add", "-A"]);
        scratch.git(&["commit", "-q", "-m", "change"]);
        let head = rev_parse(&scratch, "HEAD");
        scratch.git(&["switch", "-q", "main"]);
        scratch.git(&["merge", "-q", "--no-ff", "-m", "merge", "pr"]);
        let output = scratch.path().join(".git").join("ci-output");
        std::fs::write(&output, "").unwrap_or_else(|error| panic!("write the output: {error}"));
        let temp = scratch.path().join(".git").join("runner-temp");
        std::fs::create_dir(&temp).unwrap_or_else(|error| panic!("create the temp dir: {error}"));
        let path = |path: &Path| {
            path.to_str()
                .unwrap_or_else(|| panic!("not UTF-8"))
                .to_owned()
        };
        let (output_path, temp_path) = (path(&output), path(&temp));
        let run = run_step(
            scratch.path(),
            run,
            &[
                ("GITHUB_EVENT_NAME", "pull_request"),
                ("GITHUB_OUTPUT", &output_path),
                ("RUNNER_TEMP", &temp_path),
                ("BASE_SHA", &base_sha),
                ("PR_HEAD_SHA", &head),
            ],
        );
        let written =
            std::fs::read_to_string(&output).unwrap_or_else(|error| panic!("read: {error}"));
        (run, written)
    };

    // The base decides, even against the copy under review.
    let (run, written) = decide(Some(stub_classifier(true)));
    assert!(run.success, "{}{}", run.stdout, run.stderr);
    assert_eq!(written, decision(true, true), "the base said code=true");
    // The control: a base that agrees with the copy under review is followed too.
    let (run, written) = decide(Some(stub_classifier(false)));
    assert!(run.success, "{}{}", run.stdout, run.stderr);
    assert_eq!(written, decision(false, false), "the base said code=false");
    // A base without a classifier, and a classifier that fails, write nothing, so every job runs,
    // and the step succeeds with a warning.
    for (name, base) in [
        ("no classifier", None),
        (
            "a failing classifier",
            Some("#!/usr/bin/env bash\nexit 3\n".to_owned()),
        ),
        (
            "a classifier that writes a skip, then fails",
            Some(format!("{}exit 3\n", stub_classifier(false))),
        ),
    ] {
        let (run, written) = decide(base);
        assert!(run.success, "{name}: {}{}", run.stdout, run.stderr);
        assert!(written.is_empty(), "{name}: wrote {written:?}");
        assert!(run.stdout.contains("::warning::"), "{name}: {}", run.stdout);
    }
}

/// The ci-result step of ci.yaml.
fn ci_result_step(ci: &Value) -> Option<&Value> {
    steps(ci, "ci-result")
        .iter()
        .find(|step| text(step, "name") == "Check the needed jobs")
}

/// Each job `ci-result` needs, and the env variable its step reads the job's result from.
const RESULT_ENV: [(&str, &str); 6] = [
    ("changes", "CHANGES"),
    ("pre-commit-all", "PRE_COMMIT_ALL"),
    ("conventional-commits", "CONVENTIONAL_COMMITS"),
    ("rust", "RUST"),
    ("image", "IMAGE"),
    ("audit", "AUDIT"),
];

/// One run of the ci-result step: its name, the event, `CODE` (unset when `None`), the results
/// that are not `success`, the results `ALL` holds beyond the checked jobs', and whether it
/// passes.
struct ResultCase {
    name: &'static str,
    event: &'static str,
    code: Option<&'static str>,
    deps: Option<&'static str>,
    overrides: &'static [(&'static str, &'static str)],
    extra: &'static [&'static str],
    passes: bool,
}

/// Runs ci.yaml's ci-result step, as written, on `case`.
fn ci_result(step: &Value, case: &ResultCase) -> Run {
    let mut env = vec![("EVENT".to_owned(), case.event.to_owned())];
    if let Some(code) = case.code {
        env.push(("CODE".to_owned(), code.to_owned()));
    }
    if let Some(deps) = case.deps {
        env.push(("DEPS".to_owned(), deps.to_owned()));
    }
    let mut all = Vec::new();
    for (job, variable) in RESULT_ENV {
        let result = case
            .overrides
            .iter()
            .find(|(name, _)| *name == job)
            .map_or("success", |(_, result)| result);
        env.push((variable.to_owned(), result.to_owned()));
        all.push(result);
    }
    all.extend_from_slice(case.extra);
    env.push(("ALL".to_owned(), all.join(" ")));
    let pairs: Vec<(&str, &str)> = env
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    run_step(&root, text(step, "run"), &pairs)
}

const DOCS_SKIPS: &[(&str, &str)] = &[("rust", "skipped"), ("image", "skipped")];

/// The cases of the ci-result step: the allowed skips, the same skips where they are not allowed,
/// every other result, a missing result and a needed job the step does not check.
#[expect(
    clippy::too_many_lines,
    reason = "a table of data, one row per case: splitting it would only scatter the cases"
)]
fn result_cases() -> Vec<ResultCase> {
    let case = |name, event, code, overrides, passes| ResultCase {
        name,
        event,
        code,
        deps: None,
        overrides,
        extra: &[],
        passes,
    };
    let audit = |name, event, deps, result, passes| ResultCase {
        name,
        event,
        code: Some("true"),
        deps,
        overrides: match result {
            "skipped" => &[("audit", "skipped")],
            _ => &[("audit", "failure")],
        },
        extra: &[],
        passes,
    };
    let pr = "pull_request";
    vec![
        case("all success", pr, Some("true"), &[], true),
        case("all success on a push", "push", Some("true"), &[], true),
        audit(
            "audit skipped, deps=false, pull request",
            pr,
            Some("false"),
            "skipped",
            true,
        ),
        audit(
            "audit skipped, deps=false, push",
            "push",
            Some("false"),
            "skipped",
            true,
        ),
        audit(
            "audit skipped, deps=false, dispatch",
            "workflow_dispatch",
            Some("false"),
            "skipped",
            true,
        ),
        audit(
            "audit skipped, deps=true",
            pr,
            Some("true"),
            "skipped",
            false,
        ),
        audit(
            "audit skipped, deps=true, push",
            "push",
            Some("true"),
            "skipped",
            false,
        ),
        audit("audit skipped, deps empty", pr, Some(""), "skipped", false),
        audit("audit skipped, no deps", "push", None, "skipped", false),
        audit(
            "audit skipped, deps=FALSE",
            pr,
            Some("FALSE"),
            "skipped",
            false,
        ),
        audit(
            "audit failed, deps=false",
            "push",
            Some("false"),
            "failure",
            false,
        ),
        case("docs-only skips", pr, Some("false"), DOCS_SKIPS, true),
        case("skips with code=true", pr, Some("true"), DOCS_SKIPS, false),
        case("skips with code empty", pr, Some(""), DOCS_SKIPS, false),
        case("skips with no code", pr, None, DOCS_SKIPS, false),
        case(
            "skips with code=FALSE",
            pr,
            Some("FALSE"),
            DOCS_SKIPS,
            false,
        ),
        case("skips on a push", "push", Some("false"), DOCS_SKIPS, false),
        case(
            "one skip of image",
            pr,
            Some("true"),
            &[("image", "skipped")],
            false,
        ),
        case(
            "pre-commit-all skipped on a docs-only pull request",
            pr,
            Some("false"),
            &[("pre-commit-all", "skipped")],
            false,
        ),
        case("a failure", pr, Some("true"), &[("rust", "failure")], false),
        case(
            "a cancellation",
            pr,
            Some("true"),
            &[("image", "cancelled")],
            false,
        ),
        case(
            "changes failed",
            pr,
            Some("false"),
            &[("changes", "failure")],
            false,
        ),
        case(
            "changes skipped",
            pr,
            Some("false"),
            &[("changes", "skipped")],
            false,
        ),
        case("a missing result", pr, Some("true"), &[("rust", "")], false),
        case(
            "conventional-commits skipped on a push",
            "push",
            Some("true"),
            &[("conventional-commits", "skipped")],
            true,
        ),
        case(
            "conventional-commits skipped on a pull request",
            pr,
            Some("true"),
            &[("conventional-commits", "skipped")],
            false,
        ),
        ResultCase {
            name: "a needed job the step does not check",
            event: pr,
            code: Some("true"),
            deps: None,
            overrides: &[],
            extra: &["success"],
            passes: false,
        },
    ]
}

/// ci.yaml's ci-result step, run as written, accepts a skip only where it is allowed and fails
/// on any other result, a missing one, and a needed job it does not check.
#[test]
fn ci_result_accepts_only_allowed_skips() {
    let workflow = read_yaml(CI_WORKFLOW);
    let step = ci_result_step(&workflow).unwrap_or_else(|| panic!("ci.yaml has no ci-result step"));
    for case in result_cases() {
        let run = ci_result(step, &case);
        assert_eq!(
            run.success, case.passes,
            "{}: {}{}",
            case.name, run.stdout, run.stderr
        );
        if !case.passes {
            assert!(
                run.stdout.contains("::error::"),
                "{}: {}",
                case.name,
                run.stdout
            );
        }
    }
}

/// A string field of a YAML mapping, or empty.
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The steps of `job` in `workflow`.
fn steps<'a>(workflow: &'a Value, job: &str) -> &'a [Value] {
    workflow
        .get("jobs")
        .and_then(|jobs| jobs.get(job))
        .and_then(|job| job.get("steps"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Whether `step` is the pinned checkout with `fetch-depth: 2`.
fn deep_checkout(step: &Value) -> bool {
    text(step, "uses").starts_with("actions/checkout@")
        && step
            .get("with")
            .and_then(|with| with.get("fetch-depth"))
            .and_then(Value::as_u64)
            == Some(2)
}

/// The problems of the docs-only skip's wiring in ci.yaml (`ci`) and integration.yaml
/// (`integration`).
fn skip_wiring_problems(ci: &Value, integration: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let jobs = yaml::jobs(ci);
    let job = |name: &str| ci.get("jobs").and_then(|jobs| jobs.get(name));

    for (name, expected) in [
        ("rust", CI_RUN_IF),
        ("image", CI_RUN_IF),
        ("audit", AUDIT_RUN_IF),
    ] {
        let condition = job(name).map(|job| text(job, "if")).unwrap_or_default();
        if condition != expected {
            problems.push(format!("{name} runs on {condition:?}, not {expected:?}"));
        }
        if !jobs
            .get(name)
            .is_some_and(|job| job.needs.iter().any(|need| need == "changes"))
        {
            problems.push(format!("{name} does not need changes"));
        }
    }

    let outputs = job("changes").and_then(|job| job.get("outputs"));
    for name in ["code", "deps"] {
        let expected = format!("${{{{ steps.changes.outputs.{name} }}}}");
        if outputs
            .and_then(|outputs| outputs.get(name))
            .and_then(Value::as_str)
            != Some(expected.as_str())
        {
            problems.push(format!(
                "the changes job does not declare {name}: {expected}"
            ));
        }
    }

    for (file, workflow, job) in [
        ("ci.yaml", ci, "changes"),
        ("integration.yaml", integration, "integration"),
    ] {
        let steps = steps(workflow, job);
        let decide = steps.iter().position(|step| {
            text(step, "id") == "changes" && text(step, "run").contains("scripts/ci-changes.sh")
        });
        match decide {
            None => problems.push(format!(
                "{file}: {job} has no changes step running ci-changes.sh"
            )),
            Some(index) => {
                if !steps[..index].iter().any(deep_checkout) {
                    problems.push(format!(
                        "{file}: {job} runs ci-changes.sh without a fetch-depth: 2 checkout"
                    ));
                }
            }
        }
    }

    let needed: BTreeSet<&str> = jobs
        .get("ci-result")
        .map(|job| job.needs.iter().map(String::as_str).collect())
        .unwrap_or_default();
    problems.extend(result_step_problems(ci, &needed));
    problems.extend(suite_problems(integration));
    problems.extend(trusted_copy_problems(ci, integration));
    problems
}

/// The problems of ci.yaml's ci-result step: it reads every needed job's result into a variable
/// of its own and checks it, reads `ALL`, and runs no script of the repository, so only the
/// workflow decides.
fn result_step_problems(ci: &Value, needed: &BTreeSet<&str>) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(step) = ci_result_step(ci) else {
        return vec!["ci-result has no \"Check the needed jobs\" step".to_owned()];
    };
    let run = text(step, "run");
    let env = step.get("env");
    let read = |variable: &str| {
        env.and_then(|env| env.get(variable))
            .and_then(Value::as_str)
    };
    for job in needed {
        let Some((_, variable)) = RESULT_ENV.iter().find(|(name, _)| name == job) else {
            problems.push(format!(
                "ci-result needs {job}, which RESULT_ENV does not name"
            ));
            continue;
        };
        if read(variable) != Some(format!("${{{{ needs.{job}.result }}}}").as_str()) {
            problems.push(format!("ci-result reads no result for {job}"));
        }
        if !run.contains(&format!("check {job} \"${{{variable}:-}}\"")) {
            problems.push(format!("ci-result does not check {job}"));
        }
    }
    for (variable, expected) in [
        ("EVENT", "${{ github.event_name }}"),
        ("CODE", "${{ needs.changes.outputs.code }}"),
        ("DEPS", "${{ needs.changes.outputs.deps }}"),
    ] {
        if read(variable) != Some(expected) {
            problems.push(format!(
                "ci-result does not read {variable} from {expected}"
            ));
        }
    }
    if read("ALL") != Some("${{ join(needs.*.result, ' ') }}") {
        problems.push("ci-result does not read ALL".to_owned());
    }
    if run.contains("scripts/") {
        problems.push("ci-result runs a repository script".to_owned());
    }
    if steps(ci, "ci-result")
        .iter()
        .any(|step| !text(step, "uses").is_empty())
    {
        problems.push("ci-result runs an action".to_owned());
    }
    problems
}

/// The problems of integration.yaml's suite steps: each after the changes step runs on
/// [`SUITE_RUN_IF`], but the docs-only notice on its inverse and the fork notice on its own.
fn suite_problems(integration: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let suite = steps(integration, "integration");
    let after = suite
        .iter()
        .position(|step| text(step, "id") == "changes")
        .map_or(suite.len(), |index| index + 1);
    for step in &suite[after..] {
        let name = text(step, "name");
        let condition = text(step, "if");
        let expected = if name.contains("docs-only") {
            DOCS_NOTICE_IF
        } else if name.contains("fork") {
            FORK_NOTICE_IF
        } else {
            SUITE_RUN_IF
        };
        if condition != expected {
            problems.push(format!(
                "integration.yaml: {name:?} runs on {condition:?}, not {expected:?}"
            ));
        }
    }
    if !suite.iter().any(|step| text(step, "if") == DOCS_NOTICE_IF) {
        problems.push("integration.yaml has no docs-only notice".to_owned());
    }
    problems
}

/// The env a step needs to read the base branch's copy of a script.
const BASE_SHA_ENV: &str = "${{ github.event.pull_request.base.sha }}";

/// The problems of the trusted classifier: on a pull request both workflows decide with the base
/// branch's `ci-changes.sh`, with the same step text in each.
fn trusted_copy_problems(ci: &Value, integration: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let decide = |workflow: &Value, job: &str| {
        steps(workflow, job)
            .iter()
            .find(|step| text(step, "id") == "changes")
            .cloned()
    };
    let ci_step = decide(ci, "changes");
    let integration_step = decide(integration, "integration");
    for (file, step) in [
        ("ci.yaml", &ci_step),
        ("integration.yaml", &integration_step),
    ] {
        let Some(step) = step else { continue };
        let base_env = step
            .get("env")
            .and_then(|env| env.get("BASE_SHA"))
            .and_then(Value::as_str)
            == Some(BASE_SHA_ENV);
        if !text(step, "run").contains("git show \"${BASE_SHA}:scripts/ci-changes.sh\"")
            || !base_env
        {
            problems.push(format!(
                "{file}: the changes step does not run the base branch's classifier"
            ));
        }
    }
    if let (Some(ci_step), Some(integration_step)) = (&ci_step, &integration_step)
        && text(ci_step, "run") != text(integration_step, "run")
    {
        problems.push("the two changes steps run different scripts".to_owned());
    }
    problems
}

/// The docs-only skip is wired as decided: `rust` and `image` skip only on the changes job's
/// explicit `false`, both workflows decide with the base branch's ci-changes.sh on a two-deep
/// checkout, ci-result checks every job it needs inline, and every suite step of
/// integration.yaml runs unless the same decision says docs only.
#[test]
fn the_docs_only_skip_is_wired() {
    let problems = skip_wiring_problems(&read_yaml(CI_WORKFLOW), &read_yaml(INTEGRATION_WORKFLOW));
    assert!(problems.is_empty(), "{problems:#?}");
}

/// The `env:` line a step needs to read the base branch's copy of a script.
const BASE_SHA_LINE: &str = "          BASE_SHA: ${{ github.event.pull_request.base.sha }}\n";

/// The negative control of the wiring check: each edit it exists to stop is reported.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "a table of data, one row per mutation: splitting it would only scatter the cases"
)]
fn the_docs_only_skip_wiring_rules() {
    let repo = meta::repo();
    let ci = repo.read(CI_WORKFLOW);
    let integration = repo.read(INTEGRATION_WORKFLOW);
    let cases: [(&str, String, String, &str); 16] = [
        (
            "ci-result without the DEPS binding",
            ci.replacen("          DEPS: ${{ needs.changes.outputs.deps }}\n", "", 1),
            integration.clone(),
            "ci-result does not read DEPS from",
        ),
        (
            "an audit that skips on anything but false",
            ci.replacen(
                "needs.changes.outputs.deps != 'false'",
                "needs.changes.outputs.deps == 'true'",
                1,
            ),
            integration.clone(),
            "audit runs on",
        ),
        (
            "a rust condition that skips on anything but false",
            ci.replacen(
                "needs.changes.outputs.code != 'false'",
                "needs.changes.outputs.code == 'true'",
                1,
            ),
            integration.clone(),
            "rust runs on",
        ),
        (
            "a shallow checkout before ci-changes.sh",
            ci.replacen(
                "          fetch-depth: 2\n",
                "          fetch-depth: 1\n",
                1,
            ),
            integration.clone(),
            "without a fetch-depth: 2 checkout",
        ),
        (
            "a suite step without the docs condition",
            ci.clone(),
            integration.replacen(SUITE_RUN_IF, "env.FROM_FORK != 'true'", 1),
            "integration.yaml: \"Set up Rust\" runs on",
        ),
        (
            "the changes job without its deps output",
            ci.replacen("deps: ${{ steps.changes.outputs.deps }}", "", 1),
            integration.clone(),
            "does not declare deps",
        ),
        (
            "ci-result without the result of image",
            ci.replacen("          IMAGE: ${{ needs.image.result }}\n", "", 1),
            integration.clone(),
            "ci-result reads no result for image",
        ),
        (
            "ci-result without the check of image",
            ci.replacen(
                "          check image \"${IMAGE:-}\" \"${docs_only}\"\n",
                "",
                1,
            ),
            integration.clone(),
            "ci-result does not check image",
        ),
        (
            "ci-result without ALL",
            ci.replacen("          ALL: ${{ join(needs.*.result, ' ') }}\n", "", 1),
            integration.clone(),
            "ci-result does not read ALL",
        ),
        (
            "ci-result running a repository script",
            ci.replacen(
                "          failed=()\n",
                "          scripts/decide.sh\n          failed=()\n",
                1,
            ),
            integration.clone(),
            "ci-result runs a repository script",
        ),
        (
            "ci-result running an action",
            ci.replacen(
                "      # Each needed job's result by name",
                "      - uses: actions/checkout@v7\n\n      # Each needed job's result by name",
                1,
            ),
            integration.clone(),
            "ci-result runs an action",
        ),
        (
            "ci-result needing a job RESULT_ENV does not name",
            ci.replacen(
                "      - audit\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n",
                "      - audit\n      - extra-job\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n",
                1,
            ),
            integration.clone(),
            "ci-result needs extra-job, which RESULT_ENV does not name",
        ),
        (
            "the ci.yaml changes step without BASE_SHA",
            ci.replacen(BASE_SHA_LINE, "", 1),
            integration.clone(),
            "ci.yaml: the changes step does not run the base branch's classifier",
        ),
        (
            "the integration.yaml changes step without BASE_SHA",
            ci.clone(),
            integration.replacen(BASE_SHA_LINE, "", 1),
            "integration.yaml: the changes step does not run the base branch's classifier",
        ),
        (
            "integration deciding with the copy under review",
            ci.clone(),
            integration.replacen(
                "git show \"${BASE_SHA}:scripts/ci-changes.sh\" >\"${classifier}\"",
                "cat scripts/ci-changes.sh >\"${classifier}\"",
                1,
            ),
            "integration.yaml: the changes step does not run the base branch's classifier",
        ),
        (
            "two changes steps that differ",
            ci.clone(),
            integration.replacen(
                "scripts/ci-changes.sh failed; every check runs",
                "the classifier failed",
                1,
            ),
            "the two changes steps run different scripts",
        ),
    ];
    for (name, ci, integration, expected) in cases {
        let problems = skip_wiring_problems(
            &parse(CI_WORKFLOW, &ci),
            &parse(INTEGRATION_WORKFLOW, &integration),
        );
        assert!(
            problems.iter().any(|problem| problem.contains(expected)),
            "{name}: {problems:#?}"
        );
    }
}

/// Only ci-changes.sh writes the decision: no step of any workflow writes `code=` or `deps=` to
/// `GITHUB_OUTPUT` itself.
#[test]
fn only_ci_changes_writes_the_decision() {
    let repo = meta::repo();
    let writes = |content: &str| {
        content.lines().any(|line| {
            line.contains("GITHUB_OUTPUT") && (line.contains("code=") || line.contains("deps="))
        })
    };
    let workflows = repo.files_under(".github/workflows", &[".yaml", ".yml"]);
    assert!(
        !workflows.is_empty(),
        "no workflow found; the check would read nothing"
    );
    for file in workflows {
        assert!(
            !writes(&repo.read(&file)),
            "{file} writes code= or deps= to GITHUB_OUTPUT itself"
        );
    }
    // The control: a step that writes the decision itself is seen.
    assert!(writes(
        "          echo \"code=true\" >>\"${GITHUB_OUTPUT}\""
    ));
}
