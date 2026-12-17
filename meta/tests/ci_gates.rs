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

//! Every CI gate is required, and a change skips only the jobs it cannot affect: the rules that
//! decide it (`.github/ci-changes.rules`), and the wiring of `ci.yaml` and `integration.yaml` to
//! gh-composite-actions' `ci-changes` and `ci-result`. A skip is allowed only on an explicit
//! `false`; anything that cannot be judged runs every check. `pre-commit-all` skips only the hooks
//! a needed job runs instead. The checks are `repo_meta::ci`'s, which holds their negative controls;
//! the ones here show that each check reads this repository's own files.

use repo_meta::ci::{
    AuditSplit, ChangeRules, CiGates, CiWiring, GatedSteps, JobSkip, Output, cache_problems,
    python_problems,
};
use repo_meta::yaml::{self, Value};
use repo_meta::{Problem, report, strings};

const CI: &str = ".github/workflows/ci.yaml";
const INTEGRATION: &str = ".github/workflows/integration.yaml";
const WARM_UP: &str = ".github/workflows/pre-commit-warmup.yaml";
const RULES: &str = ".github/ci-changes.rules";
const HOOKS: &str = ".pre-commit-config.yaml";

/// The jobs that only post review comments on a pull request: no gates, because `pre-commit-all`
/// runs the same hooks on every file, so `ci-result` does not need them.
const ANNOTATE_ONLY: &[&str] = &[
    "actionlint",
    "pre-commit-hooks",
    "markdownlint",
    "shellcheck",
    "yamllint",
];

/// For each hook `pre-commit-all` may skip, the ci.yaml job that runs it instead.
const GATES: CiGates<'static> = CiGates {
    result_job: "ci-result",
    pre_commit_job: "pre-commit-all",
    annotate_only: ANNOTATE_ONLY,
    skipped_hook_runners: &[("cargo-test", "rust"), ("cargo-deny", "audit")],
};

const WIRING: CiWiring<'static> = CiWiring {
    file: CI,
    result_job: "ci-result",
    changes_job: "changes",
    annotate_only: ANNOTATE_ONLY,
    skips: &[
        JobSkip::non_pr("conventional-commits"),
        JobSkip::unneeded("rust", Output::Code),
        JobSkip::unneeded("image", Output::Code),
        JobSkip::unneeded("audit", Output::Deps),
    ],
};

const AUDIT: AuditSplit<'static> = AuditSplit {
    file: CI,
    offline_job: "rust",
    audit_job: "audit",
    audit_command: "make rust-deny",
};

/// The integration suite's job, which reports on every run. A pull request from a fork gets no
/// dhi.io token, so there it runs nothing but its warning.
const SUITE: GatedSteps<'static> = GatedSteps {
    file: INTEGRATION,
    job: "integration",
    guard: Some("env.FROM_FORK != 'true'"),
};

fn parse(file: &str, content: &str) -> Value {
    yaml::parse(file, content).unwrap_or_else(|problem| panic!("{problem}"))
}

/// Every problem of the two workflows, given their text, with the repository's other files.
fn workflow_problems(ci: &str, integration: &str) -> Vec<Problem> {
    let repo = meta::repo();
    let (ci, integration) = (parse(CI, ci), parse(INTEGRATION, integration));
    let warm_up = parse(WARM_UP, &repo.read(WARM_UP));
    let hooks = yaml::pre_commit_hooks(HOOKS, &parse(HOOKS, &repo.read(HOOKS)))
        .unwrap_or_else(|problem| panic!("{problem}"));
    let mut problems = WIRING.problems(&ci);
    problems.extend(GATES.skip_problems(&yaml::jobs(&ci), &hooks));
    problems.extend(AUDIT.problems(&ci));
    problems.extend(SUITE.problems(&integration));
    problems.extend(cache_problems(&[(CI, &ci), (INTEGRATION, &integration)]));
    problems.extend(python_problems(&[(CI, &ci), (WARM_UP, &warm_up)]));
    // The verdict is ci-result's only step: no checkout, so no script of the commit under test runs
    // before it.
    let steps = ci["jobs"][WIRING.result_job]["steps"].as_array();
    if steps.map(Vec::len) != Some(1) {
        problems.push(Problem::at(
            CI,
            "ci-result runs another step than the verdict",
        ));
    }
    problems
}

/// Every problem of the rules `content` for this repository's tracked files. CI's audit job reads
/// ci.yaml besides cargo-deny's own inputs.
fn rules_problems(content: &str) -> Vec<Problem> {
    ChangeRules::parse(RULES, content)
        .unwrap_or_else(|problem| panic!("{problem}"))
        .problems(&meta::repo().tracked(&[]), &[CI])
}

#[test]
fn the_workflows_skip_only_on_the_decision() {
    let repo = meta::repo();
    let problems = workflow_problems(&repo.read(CI), &repo.read(INTEGRATION));
    assert!(problems.is_empty(), "{}", report(&problems));
}

#[test]
fn every_tracked_file_has_a_rule() {
    let content = meta::repo().read(RULES);
    let problems = rules_problems(&content);
    assert!(problems.is_empty(), "{}", report(&problems));

    let rules = ChangeRules::parse(RULES, &content).unwrap_or_else(|problem| panic!("{problem}"));
    let (none, code, both): (&[Output], &[Output], &[Output]) =
        (&[], &[Output::Code], &[Output::Code, Output::Deps]);
    for (path, needed) in [
        ("docs/architecture.md", Some(none)),
        ("docs/assets/icon.svg", Some(none)),
        ("tools/docs/uv.lock", Some(none)),
        // A source file, a script and a manifest keep their checks wherever they are, and so does
        // the Markdown among the test data.
        ("docs/example.rs", Some(code)),
        ("docs/example.sh", Some(code)),
        ("tools/docs/Cargo.toml", Some(both)),
        ("tests/testdata/parity/README.md", Some(code)),
        ("deployments/docker/Dockerfile", Some(code)),
        (INTEGRATION, Some(code)),
        (CI, Some(both)),
        ("Cargo.lock", Some(both)),
        // Another kind of file under docs/ is documentation to no rule, so it runs everything.
        ("docs/example.py", None),
    ] {
        assert_eq!(rules.outputs(path), needed, "{path}");
    }
}

/// Negative control: a tracked file without a rule, and a dependency input whose rule forgets the
/// audit.
#[test]
fn the_rules_check_reads_the_real_files() {
    let content = meta::repo().read(RULES);
    for (from, to, want) in [
        ("none       LICENSE\n", "", "no rule matches \"LICENSE\""),
        (
            "code,deps  deny.toml",
            "code  deny.toml",
            "a change to \"deny.toml\" does not need deps",
        ),
    ] {
        let altered = content.replacen(from, to, 1);
        assert_ne!(altered, content, "{from:?} is gone");
        let problems = strings(&rules_problems(&altered));
        assert!(
            problems.iter().any(|problem| problem.contains(want)),
            "{from:?} -> {to:?}: {problems:#?}"
        );
    }
}

/// Negative control: one alteration of the real workflows per check, each found for its own reason.
#[test]
fn the_checks_read_the_real_workflows() {
    let repo = meta::repo();
    let (ci, integration) = (repo.read(CI), repo.read(INTEGRATION));
    for (from, to, want) in [
        (
            "rust,image:code",
            "rust:code",
            "ci-result accepts the skips",
        ),
        (
            "SKIP: cargo-test,cargo-deny",
            "SKIP: cargo-test,cargo-deny,cargo-nothing",
            "skips cargo-nothing, which is no hook",
        ),
        (
            "make rust-deny-offline",
            "make rust-deny",
            "rust reads the advisories, which only audit may",
        ),
        (
            "shared-key: ci-static",
            "shared-key: ci-integration",
            "the Rust cache ci-integration has more than one writer",
        ),
        (
            "      - name: Check the needed jobs\n",
            "      - run: scripts/decide.sh\n      - name: Check the needed jobs\n",
            "ci-result runs another step than the verdict",
        ),
        (
            "python-version: \"",
            "python-version: \"9",
            "Python is not one value",
        ),
        (
            "if: env.FROM_FORK != 'true' && steps.changes.outputs.code != 'false'",
            "if: env.FROM_FORK != 'true' && steps.changes.outputs.code == 'true'",
            "does not run if: env.FROM_FORK != 'true' && steps.changes.outputs.code != 'false'",
        ),
        (
            "if: env.FROM_FORK != 'true' && steps.changes.outputs.code != 'false'",
            "if: steps.changes.outputs.code != 'false'",
            "does not run if: env.FROM_FORK != 'true' && steps.changes.outputs.code != 'false'",
        ),
    ] {
        let altered = [&ci, &integration].map(|text| text.replacen(from, to, 1));
        assert_ne!(
            altered,
            [ci.clone(), integration.clone()],
            "{from:?} is gone"
        );
        let problems = strings(&workflow_problems(&altered[0], &altered[1]));
        assert!(
            problems.iter().any(|problem| problem.contains(want)),
            "{from:?} -> {to:?}: {problems:#?}"
        );
    }
}
