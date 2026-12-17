#!/usr/bin/env bash
#
# Copyright 2026 Roberto Leinardi.
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     https://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.
#
# The one place that decides which CI jobs a run may skip: ci.yaml's changes job and
# integration.yaml's changes step both run it on the commit they checked out.
#
#   ci-changes.sh <event> <output-file> [<pr-head-sha>]
#
# Appends exactly two lines to <output-file> ($GITHUB_OUTPUT in CI): code=<true|false> (false only
# when every changed path is documentation no gate reads) and deps=<true|false> (true when a path
# is an input of make rust-deny or a path it does not know, so ci.yaml's audit job checks the
# advisories). Diagnostics,
# ::warning included, go to stdout, never to the output file. It fails closed: when it cannot prove
# which paths a pull request changes, both are true and every job runs. Off pull requests code is
# true and deps false: a push or a dispatch runs every job but audit, whose advisories the
# release's own audit job and the weekly scan check, so an advisory published against a crate
# nobody touched never turns a push to master red. On a pull request it diffs the merge commit
# GitHub built (checkout fetch-depth: 2), never the pull request as it is now, and only after
# proving HEAD is that merge: exactly two parents, the second the pull request's head.
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 || -z $2 ]]; then
  echo "usage: ci-changes.sh <event> <output-file> [<pr-head-sha>]" >&2
  exit 2
fi
event=$1
output=$2
pr_head=${3:-}

# GitHub expressions compare strings case-insensitively, so only the lowercase pair may reach an
# output: anything else is a bug here, and fails the step rather than skip a job.
emit() {
  local name value
  for name in code deps; do
    if [[ $name == code ]]; then value=$1; else value=$2; fi
    if [[ $value != true && $value != false ]]; then
      echo "ci-changes.sh: refusing to write $name=$value" >&2
      exit 1
    fi
  done
  printf 'code=%s\ndeps=%s\n' "$1" "$2" >>"$output"
  echo "code=$1 deps=$2"
}

# Every check runs: the decision cannot be established.
run_everything() {
  echo "::warning::$1; every check runs"
  emit true true
  exit 0
}

if [[ $event != pull_request ]]; then
  echo "event $event: not a pull request, every check runs but the advisories"
  emit true false
  exit 0
fi

[[ -n $pr_head ]] || run_everything "no pull request head SHA given"
parents=$(git rev-list --parents -n 1 HEAD 2>/dev/null) || run_everything "cannot read HEAD's parents"
read -r -a shas <<<"$parents"
[[ ${#shas[@]} -eq 3 ]] || run_everything "HEAD is not a merge commit (${#shas[@]} entries: $parents)"
[[ ${shas[2]} == "$pr_head" ]] || run_everything "HEAD's second parent ${shas[2]} is not the pull request head $pr_head"

diff_file=$(mktemp)
trap 'rm -f "$diff_file"' EXIT
git diff -z --no-renames --name-only "${shas[1]}" "${shas[0]}" >"$diff_file" 2>/dev/null ||
  run_everything "cannot diff the merge commit against its first parent"
[[ -s $diff_file ]] || run_everything "the merge commit changes no path"

code=false
deps=false
while IFS= read -r -d '' path; do
  case $path in
  # 1. An input of make rust-deny, or of the job that runs it.
  Cargo.lock | */Cargo.lock | Cargo.toml | */Cargo.toml | deny.toml | Makefile | .mk/* | \
    scripts/bootstrap-mk-common.sh | .cargo/* | rust-toolchain.toml | .github/workflows/ci.yaml)
    deps=true
    code=true
    ;;
  # 2. Something a gate reads, whatever directory it is in: every tracked .rs (the boundary
  # meta-tests), every script (shellcheck, the license headers), the workflows, the tooling, and
  # the trees the tests and the image read.
  *.rs | *.sh | .github/* | .claude/* | src/* | tests/* | testenv/* | meta/* | deployments/* | \
    examples/*)
    code=true
    ;;
  # 3. Documentation, by place and kind, never by place alone.
  *.md | docs/*.png | docs/*.svg | docs/*.webmanifest | docs/*.css | docs/*.html | docs/*.json | \
    docs/*.toml | overrides/*.html | tools/docs/pyproject.toml | tools/docs/uv.lock | \
    zensical.toml | LICENSE | .coderabbit.yaml | .serena/*) ;;
  # 4. Anything else: it may be anything, so every check runs, the advisories included.
  *)
    code=true
    deps=true
    ;;
  esac
done <"$diff_file"

emit "$code" "$deps"
