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

//! The rust-common pins in the root `Cargo.toml`: every dependency on rust-common names a release
//! tag `vX.Y.Z` with `version = "X.Y"`, and all of them name the same tag, so a bump moves the
//! whole set together. The check is `repo_meta::git_pins`'s, which holds its negative controls.

use repo_meta::git_pins::{RUST_COMMON_URL, root_git_pins};
use repo_meta::report;

#[test]
fn rust_common_dependencies_are_pinned_to_one_release_tag() {
    let problems = root_git_pins(&meta::repo(), RUST_COMMON_URL);
    assert!(problems.is_empty(), "{}", report(&problems));
}
