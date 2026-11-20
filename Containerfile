# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Build:  podman build -t lutshark-index \
#             --build-arg LUTSHARK_BUILD_COMMIT="$(git rev-parse HEAD)" .
# Run:    podman run --rm --read-only --cap-drop=ALL \
#             --security-opt=no-new-privileges -p 127.0.0.1:8080:8080 lutshark-index
# See docs/admin/container.rst.

# ---- build stage -----------------------------------------------------------
FROM docker.io/library/rust:1-bookworm AS build

# aws-lc-sys (TLS crypto) builds C code and may need CMake.
RUN apt-get update \
 && apt-get install -y --no-install-recommends cmake \
 && rm -rf /var/lib/apt/lists/*

# Commit of the source being built, shown in every page footer and in
# /api/v1/about (AGPL section 13). .git is not copied into the build.
ARG LUTSHARK_BUILD_COMMIT=unknown
ENV LUTSHARK_BUILD_COMMIT=${LUTSHARK_BUILD_COMMIT}

WORKDIR /src
COPY . .
RUN cargo build --release --locked -p lutshark-web

# Third-party licence attributions for every linked crate.
RUN cargo install --locked --features cli cargo-about \
 && cargo about generate --fail -o THIRD-PARTY-NOTICES.html about.hbs

# ---- runtime stage ---------------------------------------------------------
# Distroless: glibc and libgcc only, no shell, no package manager.
FROM gcr.io/distroless/cc-debian12:nonroot

COPY --from=build /src/target/release/lutshark /usr/local/bin/lutshark
COPY --from=build /src/LICENSE /src/NOTICE /src/COMMERCIAL.md \
     /src/THIRD-PARTY-NOTICES.html /usr/share/doc/lutshark/
COPY --from=build /src/config/container.toml /etc/lutshark/lutshark.toml

# Unprivileged user of the distroless image (uid 65532). The server writes
# nothing to disk, so the root file system can be mounted read-only.
USER nonroot:nonroot
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/lutshark"]
CMD ["serve", "--config", "/etc/lutshark/lutshark.toml"]
