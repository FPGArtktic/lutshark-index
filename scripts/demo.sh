#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Builds the container image, prepares example repositories and starts a
# local demo of lutshark-index on http://127.0.0.1:8080/.
#
#   scripts/demo.sh            build, prepare repositories, start
#   scripts/demo.sh stop       stop and remove the demo container
#   scripts/demo.sh clean      also remove the index volume and ./demo
#
# Environment: ENGINE (podman or docker; default: whichever is found),
# NAME and VOLUME (container and index volume, default lutshark-demo and
# lutshark-demo-data),
# PORT (default 8080), IMAGE (default localhost/lutshark-index:demo; set
# it to ghcr.io/fpgartktic/lutshark-index:edge and SKIP_BUILD=1 to use the
# published image instead of building one).
#
# Network access is needed here, on the host, to download the example
# repositories (and the build dependencies). The server itself never
# fetches anything: it only reads the repositories mounted read-only.

set -euo pipefail

cd "$(dirname "$0")/.."
ROOT=$PWD
ENGINE=${ENGINE:-$(command -v podman || command -v docker || true)}
IMAGE=${IMAGE:-localhost/lutshark-index:demo}
PORT=${PORT:-8080}
NAME=${NAME:-lutshark-demo}
VOLUME=${VOLUME:-lutshark-demo-data}
REPOS=$ROOT/demo/repos

# name, URL, branch: public Quartus projects (and the neorv32 processor,
# VHDL with its C library), cloned as they are upstream.
EXAMPLES=(
    "verilog-ethernet https://github.com/alexforencich/verilog-ethernet master"
    "neorv32-setups https://github.com/stnolting/neorv32-setups main"
    "neorv32 https://github.com/stnolting/neorv32 main"
    "fpga-partial-reconfig https://github.com/intel/fpga-partial-reconfig master"
    "arrow-sockit-ghrd https://github.com/arrow-socfpga/arrow-sockit-ghrd sockit-ghrd-19.1"
    "VHDL-SDRAM-Controller-for-DE10-Lite-FPGA-Board https://github.com/jmueller209/VHDL-SDRAM-Controller-for-DE10-Lite-FPGA-Board main"
)

die() { echo "demo: $*" >&2; exit 1; }
say() { echo "demo: $*"; }

[[ -n "$ENGINE" ]] || die "neither podman nor docker found; install one, or set ENGINE"
command -v git >/dev/null || die "git is required"

stop() {
    "$ENGINE" rm -f "$NAME" >/dev/null 2>&1 || true
}

case "${1:-start}" in
    stop)
        stop
        say "stopped"
        exit 0
        ;;
    clean)
        stop
        "$ENGINE" volume rm -f "$VOLUME" >/dev/null 2>&1 || true
        rm -rf "$ROOT/demo"
        say "removed the container, the index volume and ./demo"
        exit 0
        ;;
    start) ;;
    *) die "unknown command '$1' (use start, stop or clean)" ;;
esac

# 1. The image.
if [[ -z "${SKIP_BUILD:-}" ]]; then
    say "building $IMAGE with $(basename "$ENGINE") (the first build takes several minutes)"
    format=()
    # Podman's default OCI format drops HEALTHCHECK.
    [[ "$(basename "$ENGINE")" == podman ]] && format=(--format docker)
    "$ENGINE" build "${format[@]}" -f Containerfile -t "$IMAGE" \
        --build-arg "LUTSHARK_BUILD_COMMIT=$(git rev-parse HEAD 2>/dev/null || echo unknown)" .
else
    "$ENGINE" image inspect "$IMAGE" >/dev/null 2>&1 || "$ENGINE" pull "$IMAGE"
fi

# 2. The repositories.
mkdir -p "$REPOS"
for entry in "${EXAMPLES[@]}"; do
    read -r name url branch <<<"$entry"
    if [[ -d "$REPOS/$name" ]]; then
        say "updating $name"
        git -C "$REPOS/$name" fetch -q --tags origin "+refs/heads/$branch:refs/heads/$branch" ||
            say "  could not update $name; keeping the copy we have"
    else
        say "cloning $name"
        git clone -q --bare --single-branch -b "$branch" "$url" "$REPOS/$name"
    fi
done

# lutshark-index itself: its test fixtures are three Quartus projects
# (plain Verilog, nested Platform Designer systems, Cyclone V HPS).
rm -rf "$REPOS/lutshark-index"
git clone -q --bare "$ROOT" "$REPOS/lutshark-index"

# demo-blinky: three commits and three tags, replayed from patches.
patches=("$ROOT"/deploy/demo/demo-blinky/*.patch)
[[ -f "${patches[0]}" ]] || die "deploy/demo/demo-blinky/*.patch not found; run from a complete checkout"
if [[ ! -d "$REPOS/demo-blinky" ]]; then
    say "creating demo-blinky"
    git init -q -b main "$REPOS/demo-blinky"
    n=0
    for patch in "${patches[@]}"; do
        n=$((n + 1))
        git -C "$REPOS/demo-blinky" -c user.name=Demo -c user.email=demo@example.org \
            am -q --committer-date-is-author-date "$patch"
        git -C "$REPOS/demo-blinky" tag "v1.$((n - 1))"
    done
fi

# 3. The container: read-only, unprivileged, published on loopback only.
stop
"$ENGINE" volume create "$VOLUME" >/dev/null 2>&1 || true
say "starting $NAME"
"$ENGINE" run -d --name "$NAME" \
    -p "127.0.0.1:$PORT:8080" \
    --read-only --cap-drop=ALL --security-opt=no-new-privileges \
    --tmpfs /tmp:size=1g,mode=1777 \
    -v "$ROOT/deploy/demo/lutshark-demo.toml:/etc/lutshark/lutshark.toml:ro,z" \
    -v "$REPOS:/srv/lutshark/repos:ro,z" \
    -v "$VOLUME:/var/lib/lutshark" \
    "$IMAGE" >/dev/null

for _ in $(seq 1 60); do
    if curl -fsS "http://127.0.0.1:$PORT/healthz" >/dev/null 2>&1; then
        say "ready: http://127.0.0.1:$PORT/"
        say "the first indexing of all projects takes a few minutes; pages fill in as it progresses"
        say "logs: $(basename "$ENGINE") logs -f $NAME    stop: scripts/demo.sh stop"
        exit 0
    fi
    sleep 2
done
"$ENGINE" logs "$NAME" | tail -20 >&2
die "the server did not become healthy"
