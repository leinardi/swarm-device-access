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
// Adapted from swarm-scheduler-exporter/meta/tests/release.rs at f37392751afd,
// originally MIT-licensed, Copyright (c) 2026 Roberto Leinardi

//! What keeps the release's write access away from a build: `release.yaml` compiles the binaries in a
//! job that can write nothing and holds no secret, and the one job that publishes runs no build of
//! its own. A build runs the dependencies' build scripts and procedural macros, so whatever they
//! carry would otherwise hold the release's token, its OIDC identity and its registry login.
//!
//! The rules are rust-common's `repo_meta::release`, which holds their negative controls on a byte
//! copy of this workflow; the tests here run them on the live one with this repository's jobs and
//! steps. The step that assembles the binaries is run as it is written, in every state a fresh
//! release or a recovery can leave it (it needs `jq`).

use repo_meta::release::{Assembly, ConditionModel, ReleaseSplit};
use repo_meta::yaml::{self, Value};
use repo_meta::{Problem, report};

const RELEASE_WORKFLOW: &str = ".github/workflows/release.yaml";
const BINARY: &str = "swarm-device-access";

/// The release's jobs and the steps the rules read by name. The toolchain is set up in the
/// publisher for the release note that names it, and the image is copied by digest with skopeo,
/// which only that command's text shows as publishing.
const SPLIT: ReleaseSplit<'static> = ReleaseSplit {
    file: RELEASE_WORKFLOW,
    build: "build",
    build_command: "make rust-release-binaries ",
    publisher: "release",
    gates: &["guard", "ci-green"],
    download: "Download the built binaries",
    audit_job: "audit",
    audit_wait: "Require the audit to have passed",
    tag_gate: "Gate the tag",
    tag_gate_pushes: false,
    extra_build_actions: &[],
    extra_tool_text: &[],
    extra_publish_commands: &["\"docker://$LOCAL_IMAGE@$DIGEST\" \"docker://$IMAGE_REPO@$DIGEST\""],
    conditions: ConditionModel::DependabotRoot("dependabot"),
    publisher_toolchain: true,
};

fn release() -> Value {
    yaml::parse(RELEASE_WORKFLOW, &meta::repo().read(RELEASE_WORKFLOW))
        .unwrap_or_else(|problem| panic!("{problem}"))
}

fn assert_none(problems: &[Problem]) {
    assert!(problems.is_empty(), "{}", report(problems));
}

/// No privileged job builds, the build job holds nothing, every job after the Dependabot gate
/// writes its own condition, and nothing publishes before the last checks.
#[test]
fn the_release_keeps_the_build_away_from_its_access() {
    assert_none(&SPLIT.problems(&release()));
}

/// The repository scripts a privileged job runs, and those they run, build nothing either.
#[test]
fn the_scripts_of_the_privileged_jobs_build_nothing() {
    let repo = meta::repo();
    assert_none(&SPLIT.script_scan_problems(&release(), &|path| repo.try_read(path).ok(), &[]));
}

/// The hand-over of the built binaries holds in every state a run can publish from: a fresh
/// release, a recovery that rebuilds one platform, whose other published binary wins, and one that
/// rebuilds nothing, however the build job ended; and it refuses a binary the build did not record.
#[test]
fn every_recoverable_state_assembles_the_binaries() {
    let workflow = release();
    let assets = ["amd64", "arm64"].map(|arch| format!("{BINARY}-linux-{arch}"));
    let entries = ["amd64", "arm64"].map(|arch| format!("{BINARY}@linux/{arch}"));
    let assembly = Assembly {
        workflow: &workflow,
        split: &SPLIT,
        record: "Record the sha256 of each binary",
        assemble: "Assemble the release binaries",
        assets: &assets.each_ref().map(String::as_str),
        settings: &["APP_NAME", "PLATFORMS"],
    };
    assert_none(&assembly.plan_problems(&entries.each_ref().map(String::as_str)));
}
