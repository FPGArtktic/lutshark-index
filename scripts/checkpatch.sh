#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Run the mandatory checks of docs/process/submitting-patches.rst.
#
#   scripts/checkpatch.sh                 all checks
#   scripts/checkpatch.sh headers fmt     only the named checks
#
# Checks: headers fmt clippy test deny docs
# CI runs each check as a separate job with the same script. A check whose
# tool is missing FAILS; it is never skipped silently.

set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

ALL_CHECKS=(headers fmt clippy test deny docs)
failed=()

log() { printf '\n==> %s\n' "$*"; }

check_headers() {
    local bad=0 f head
    # Files that cannot carry a header (licence texts, generated files).
    local exempt='^(LICENSE|NOTICE|Cargo\.lock)$'
    if git ls-files --error-unmatch CLAUDE.md >/dev/null 2>&1; then
        echo "CLAUDE.md is tracked; it must never be committed" >&2
        bad=1
    fi
    while IFS= read -r f; do
        [[ "$f" =~ $exempt ]] && continue
        [[ -f "$f" ]] || continue
        case "$f" in
            *.rs|*.toml|*.yml|*.yaml|*.sh|*.py|*.rst|*.md|*.css|*.txt|*.hbs|Containerfile|MAINTAINERS|.gitignore|.editorconfig|.dockerignore|.containerignore) ;;
            *) continue ;;
        esac
        head=$(head -n 6 "$f")
        if ! grep -q 'SPDX-License-Identifier: AGPL-3.0-only' <<<"$head"; then
            echo "$f: missing 'SPDX-License-Identifier: AGPL-3.0-only'" >&2
            bad=1
        fi
        if ! grep -q 'SPDX-FileCopyrightText: ' <<<"$head"; then
            echo "$f: missing 'SPDX-FileCopyrightText:'" >&2
            bad=1
        fi
    done < <(git ls-files)
    return "$bad"
}

check_fmt()    { cargo fmt --all -- --check; }
check_clippy() { cargo clippy --workspace --all-targets --locked -- -D warnings; }
check_test()   { cargo test --workspace --locked; }

check_deny() {
    if ! cargo deny --version >/dev/null 2>&1; then
        echo "cargo-deny is not installed (cargo install --locked cargo-deny)" >&2
        return 1
    fi
    cargo deny --all-features check
}

check_docs() {
    local sphinx=sphinx-build
    if [[ -x .venv/bin/sphinx-build ]]; then
        sphinx=.venv/bin/sphinx-build
    elif ! command -v sphinx-build >/dev/null 2>&1; then
        echo "sphinx-build not found; see docs/process/documentation-guide.rst" >&2
        return 1
    fi
    "$sphinx" -W --keep-going -b html docs docs/_build/html
}

checks=("$@")
[[ ${#checks[@]} -eq 0 ]] && checks=("${ALL_CHECKS[@]}")

for c in "${checks[@]}"; do
    if ! declare -F "check_$c" >/dev/null; then
        echo "unknown check '$c' (known: ${ALL_CHECKS[*]})" >&2
        exit 2
    fi
    log "$c"
    if ! "check_$c"; then
        failed+=("$c")
    fi
done

echo
if [[ ${#failed[@]} -gt 0 ]]; then
    echo "checkpatch: FAILED: ${failed[*]}" >&2
    exit 1
fi
echo "checkpatch: all checks passed (${checks[*]})"
