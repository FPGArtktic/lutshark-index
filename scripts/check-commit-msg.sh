#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Check commit messages against docs/process/submitting-patches.rst.
#
#   scripts/check-commit-msg.sh <commit>          one commit
#   scripts/check-commit-msg.sh <base>..<head>    every commit in a range
#   scripts/check-commit-msg.sh --all             every commit on HEAD

set -euo pipefail

SUBSYSTEMS='model|hdl-verilog|hdl-vhdl|lexical|qsys|pdf|tcl|git|store|auth|web|docs|ci|build|container'

# Published commits whose Fixes: trailer is known to be wrong. History is
# never rewritten, so they are listed here with the correct reference.
#   1aebcd5 ("container: install cargo-about with its cli feature") says
#   66d86d70e8cc; the fixed commit is 66d86d71d609.
KNOWN_BAD_FIXES='1aebcd5'

if [[ $# -ne 1 ]]; then
    echo "usage: $0 <commit> | <base>..<head> | --all" >&2
    exit 2
fi

case "$1" in
    --all) mapfile -t commits < <(git rev-list --reverse HEAD) ;;
    *..*)  mapfile -t commits < <(git rev-list --reverse "$1") ;;
    *)     commits=("$(git rev-parse --verify "$1^{commit}")") ;;
esac

status=0

check_one() {
    local c=$1 bad=0 subject second author line n=0
    local -a lines
    mapfile -t lines < <(git log -1 --format=%B "$c")
    subject=${lines[0]:-}
    second=${lines[1]-}
    author=$(git log -1 --format='%an <%ae>' "$c")

    err() { echo "${c:0:12}: $*" >&2; bad=1; }

    if [[ ! "$subject" =~ ^($SUBSYSTEMS)(,\ ($SUBSYSTEMS))*:\ [^[:space:]] ]]; then
        err "subject must be '<subsystem>: <summary>' with subsystem in {${SUBSYSTEMS//|/, }}: '$subject'"
    fi
    (( ${#subject} <= 72 )) || err "subject longer than 72 characters (${#subject})"
    [[ "$subject" != *. ]] || err "subject ends with a period"
    [[ -z "$second" ]] || err "second line must be empty"

    for line in "${lines[@]:2}"; do
        n=$((n + 1))
        # Trailers, URLs and indented quotes may exceed the limit.
        if [[ "$line" =~ ^[A-Za-z-]+:\  ]] || [[ "$line" == *://* ]] || [[ "$line" == "    "* ]]; then
            continue
        fi
        (( ${#line} <= 72 )) || err "body line $((n + 2)) longer than 72 characters"
    done

    if ! printf '%s\n' "${lines[@]}" | grep -qxF "Signed-off-by: $author"; then
        err "missing 'Signed-off-by: $author' (use git commit -s)"
    fi
    local sha want have
    while IFS= read -r line; do
        if [[ ! "$line" =~ ^Fixes:\ ([0-9a-f]{12})\ \(\"(.+)\"\)$ ]]; then
            err "malformed trailer '$line' (want: Fixes: <12-char sha> (\"subject\"))"
            continue
        fi
        sha=${BASH_REMATCH[1]}
        want=${BASH_REMATCH[2]}
        [[ " $KNOWN_BAD_FIXES " == *" ${c:0:7} "* ]] && continue
        if ! have=$(git log -1 --format=%s "$sha^{commit}" 2>/dev/null); then
            err "Fixes: $sha does not name a commit in this repository"
        elif [[ "$have" != "$want" ]]; then
            err "Fixes: $sha has subject '$have', trailer says '$want'"
        fi
    done < <(printf '%s\n' "${lines[@]}" | grep '^Fixes:' || true)

    return "$bad"
}

for c in "${commits[@]}"; do
    check_one "$c" || status=1
done

if [[ $status -eq 0 ]]; then
    echo "check-commit-msg: ${#commits[@]} commit(s) OK"
fi
exit "$status"
