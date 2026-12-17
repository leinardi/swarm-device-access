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
# ci.yaml's ci-result decision: whether every job it needs succeeded, or was skipped where a skip is
# allowed. Reads one <job>=<result> line per needed job on stdin (the workflow flattens toJSON(needs)
# with jq, so this needs only bash), and EVENT, CODE and DEPS from the environment (the event name
# and the changes job's outputs). It fails unless it reads exactly one line for each job of
# EXPECTED, so a truncated or partial list cannot pass. A job it does not know may appear once and
# must succeed: on a pull request ci.yaml runs the base branch's copy of this script, which does
# not know a job the pull request adds, and holds that job to success, never to a skip.
#
# A skipped job passes only where a skip is allowed: conventional-commits off pull requests, and
# rust and image on a pull request whose changes job wrote exactly code=false. Every other result
# but success fails, and so does a missing, empty or malformed decision.
set -euo pipefail

EXPECTED=(changes pre-commit-all conventional-commits rust image)
event=${EVENT:-}
code=${CODE:-}

# Whether job may end with result although it did not succeed.
allowed_skip() {
  [[ $2 == "skipped" ]] || return 1
  case $1 in
  conventional-commits) [[ $event != "pull_request" ]] ;;
  rust | image) [[ $event == "pull_request" && $code == "false" ]] ;;
  *) return 1 ;;
  esac
}

declare -A results=()
problems=()
failed=()
while IFS= read -r line || [[ -n $line ]]; do
  if [[ ! $line =~ ^([A-Za-z_][A-Za-z0-9_-]*)=([a-z_]+)$ ]]; then
    problems+=("malformed line: '$line'")
    continue
  fi
  job=${BASH_REMATCH[1]}
  result=${BASH_REMATCH[2]}
  known=false
  for name in "${EXPECTED[@]}"; do
    if [[ $name == "$job" ]]; then known=true; fi
  done
  if [[ -v results[$job] ]]; then
    problems+=("duplicate job: $job")
  else
    results[$job]=$result
    if [[ $known == false && $result != "success" ]]; then
      failed+=("$job: $result")
    fi
  fi
done

for job in "${EXPECTED[@]}"; do
  if [[ ! -v results[$job] ]]; then
    problems+=("missing job: $job")
    continue
  fi
  result=${results[$job]}
  if [[ $result == "success" ]] || allowed_skip "$job" "$result"; then
    continue
  fi
  failed+=("$job: $result")
done

if [[ ${#problems[@]} -gt 0 ]]; then
  echo "::error::The needed jobs could not be read:"
  printf '%s\n' "${problems[@]}"
  exit 1
fi
if [[ ${#failed[@]} -gt 0 ]]; then
  echo "::error::Needed jobs did not succeed:"
  printf '%s\n' "${failed[@]}"
  exit 1
fi
echo "Every needed job succeeded."
