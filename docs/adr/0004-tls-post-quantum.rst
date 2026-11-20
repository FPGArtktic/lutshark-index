.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0004: TLS with rustls, aws-lc-rs and post-quantum key exchange
==================================================================

:Status: accepted
:Date: 2026-11-20

Context
-------

Audit results and source code of FPGA designs are sensitive for years.
Traffic recorded today could be decrypted later once large quantum
computers break elliptic-curve key exchange ("harvest now, decrypt
later"). The server should be able to serve HTTPS itself, without
requiring a reverse proxy.

Decision
--------

* HTTPS is served with rustls 0.23 and the aws-lc-rs crypto provider only;
  ring is not enabled.
* Key exchange prefers the hybrid group ``X25519MLKEM768`` (ML-KEM-768,
  FIPS 203, combined with X25519), then ``X25519``, ``secp256r1`` and
  ``secp384r1`` for older clients. The hybrid is at least as strong as
  X25519 alone even if ML-KEM were broken.
* TLS 1.3 only by default. TLS 1.2 (no post-quantum key exchange) requires
  ``server.tls.allow_tls12 = true`` and logs a warning.
* HTTPS responses carry HSTS.

Licence check: aws-lc-rs 1.19 is ``ISC AND (Apache-2.0 OR ISC)``;
aws-lc-sys 0.47 is a combination of ISC, Apache-2.0, MIT and BSD-3-Clause
(``Apache-2.0 OR ISC OR MIT-0`` for some parts) and no longer contains
OpenSSL-licensed code. All of these are within the ``deny.toml``
allow-list, so no licence exception was needed.

Alternatives
------------

ring provider
   Pure Rust/assembly, but no ML-KEM; it would not provide post-quantum
   key exchange.
OpenSSL bindings
   A C TLS stack with a larger attack surface, and an extra system
   dependency in the container.
Reverse proxy only
   Still supported (serve plain HTTP on loopback), but makes the security
   of the deployment depend on a component outside the project.

Consequences
------------

* aws-lc-sys compiles C and assembly code at build time; the build needs a
  C compiler (and CMake on some targets).
* Post-quantum signatures (ML-DSA certificates) are not used yet; they
  require support in browsers and certificate authorities. Authentication
  of the server therefore remains classic; only confidentiality is
  protected against future quantum attacks.
