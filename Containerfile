# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Build:  podman build -t lutshark-index \
#             --build-arg LUTSHARK_BUILD_COMMIT="$(git rev-parse HEAD)" .
# Run:    podman run --rm --read-only --cap-drop=ALL \
#             --security-opt=no-new-privileges -p 127.0.0.1:8080:8080 lutshark-index
# See docs/admin/container.rst.

# ---- slang (Verilog/SystemVerilog elaboration, ADR-0003) -------------------
# Built on bookworm like the runtime image, with libstdc++ linked statically
# (the runtime image has glibc and libgcc only). slang needs CMake >= 3.28,
# newer than bookworm's, so CMake comes from PyPI; the source is pinned by
# its checksum. Its build downloads its own dependencies (fmt, Boost).
FROM docker.io/library/rust:1-bookworm AS slang
ARG SLANG_VERSION=12.2
ARG SLANG_SHA256=29c8dee801e489e10f84ebc8a65b641bbcee18614fd183223b35e85c2461b6ab
RUN apt-get update \
 && apt-get install -y --no-install-recommends python3-pip \
 && rm -rf /var/lib/apt/lists/* \
 && pip install --no-cache-dir --break-system-packages cmake==3.31.6
WORKDIR /slang
RUN curl -fsSL -o slang.tar.gz \
      "https://github.com/MikePopoloski/slang/archive/refs/tags/v${SLANG_VERSION}.tar.gz" \
 && echo "${SLANG_SHA256}  slang.tar.gz" | sha256sum -c - \
 && tar -xzf slang.tar.gz \
 && cmake -S "slang-${SLANG_VERSION}" -B build -DCMAKE_BUILD_TYPE=Release \
      -DSLANG_INCLUDE_TESTS=OFF -DSLANG_INCLUDE_TOOLS=ON \
      -DCMAKE_EXE_LINKER_FLAGS="-static-libstdc++ -static-libgcc" \
 && cmake --build build -j"$(nproc)" --target slang_driver \
 && cp build/bin/slang /usr/local/bin/slang \
 && cp "slang-${SLANG_VERSION}/LICENSE" /slang/LICENSE \
 && /usr/local/bin/slang --version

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
# slang, run by the Verilog frontend inside its limited helper process.
COPY --from=slang /usr/local/bin/slang /usr/local/bin/slang
COPY --from=slang /slang/LICENSE /usr/share/doc/lutshark/slang-LICENSE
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
