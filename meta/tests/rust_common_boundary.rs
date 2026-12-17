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

//! The crates whose types cross rust-common's public API are one package each in this workspace's
//! graph, and the ones rust-common re-exports are taken through the re-export, not declared here:
//! prometheus-client as `service_kit::prometheus_client`, bollard as `testenv_core::bollard`. Two
//! copies compile apart and fail at the boundary with E0277 or E0308 (a prometheus-client 0.26 of
//! the daemon's own beside service-kit's 0.25 did, in pull request #74). The check is
//! `repo_meta::boundary`'s, which holds its negative controls, on
//! `cargo metadata --locked --all-features` (CI runs `cargo fetch --locked` first). This repository
//! needs no exception.

use repo_meta::boundary::check;
use repo_meta::git_pins::RUST_COMMON_URL;
use repo_meta::report;

#[test]
fn every_boundary_crate_is_one_package_and_none_is_declared_beside_its_reexport() {
    let problems = check(meta::repo().root(), RUST_COMMON_URL, &[]);
    assert!(problems.is_empty(), "{}", report(&problems));
}
