#!/usr/bin/env bash
# Mutation-tests changes since HEAD; `--no-prefix` overrides `diff.mnemonicPrefix`.
set -euo pipefail
git diff --no-prefix HEAD | cargo mutants --in-diff /dev/stdin --timeout 1 --jobs 4
