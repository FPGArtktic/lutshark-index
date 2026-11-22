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

# Mount points for the volumes, owned by the runtime user (uid 65532).
RUN mkdir -p /out/var/lib/lutshark /out/srv/lutshark/repos

# ---- runtime stage ---------------------------------------------------------
# Distroless: glibc and libgcc only, no shell, no package manager.
FROM gcr.io/distroless/cc-debian12:nonroot

COPY --from=build /src/target/release/lutshark /usr/local/bin/lutshark
COPY --from=build /src/LICENSE /src/NOTICE /src/COMMERCIAL.md \
     /src/THIRD-PARTY-NOTICES.html /usr/share/doc/lutshark/
# Licences of the fonts compiled into the binary for PDF reports.
COPY --from=build /src/crates/lutshark-pdf/fonts/Roboto-LICENSE \
     /src/crates/lutshark-pdf/fonts/GoMono-LICENSE /usr/share/doc/lutshark/fonts/
# VHDL standard libraries (std, ieee) read by the VHDL frontend, with
# their licences (ADR-0013); owned by root, read-only for the server.
COPY --from=build /src/crates/lutshark-hdl-vhdl/vhdl_libraries /usr/share/lutshark/vhdl_libraries
COPY --from=build /src/config/container.toml /etc/lutshark/lutshark.toml
COPY --from=build --chown=65532:65532 /out/var/lib/lutshark /var/lib/lutshark
COPY --from=build --chown=65532:65532 /out/srv/lutshark /srv/lutshark

ARG LUTSHARK_BUILD_COMMIT=unknown
LABEL org.opencontainers.image.title="lutshark-index" \
      org.opencontainers.image.description="Source-level cross-referencer for Quartus FPGA projects" \
      org.opencontainers.image.source="https://github.com/FPGArtktic/lutshark-index" \
      org.opencontainers.image.licenses="AGPL-3.0-only" \
      org.opencontainers.image.revision="${LUTSHARK_BUILD_COMMIT}"

# State lives only in volumes; the image itself is replaceable:
#   /etc/lutshark/lutshark.toml  configuration (mount read-only)
#   /var/lib/lutshark            data: users file, index (read-write)
#   /srv/lutshark/repos          git repositories to index (read-only)
VOLUME ["/var/lib/lutshark"]

# Unprivileged user of the distroless image (uid 65532). The root file
# system can be mounted read-only.
USER nonroot:nonroot
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["/usr/local/bin/lutshark", "healthcheck", "--config", "/etc/lutshark/lutshark.toml"]
ENTRYPOINT ["/usr/local/bin/lutshark"]
CMD ["serve", "--config", "/etc/lutshark/lutshark.toml"]
