.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

HTTPS and post-quantum key exchange
===================================

The server can terminate TLS itself:

.. code-block:: toml

   [server]
   bind = "0.0.0.0:8443"

   [server.tls]
   cert = "/etc/lutshark/tls/fullchain.pem"
   key = "/etc/lutshark/tls/privkey.pem"
   allow_tls12 = false

``cert``
   PEM file with the certificate chain, leaf certificate first.
``key``
   PEM file with the private key (PKCS#8, PKCS#1 or SEC1).
``allow_tls12`` (default ``false``)
   Also accept TLS 1.2. Off by default: TLS 1.2 has no post-quantum key
   exchange.

Without ``[server.tls]`` the server speaks plain HTTP, which is fine on
loopback or behind a TLS-terminating reverse proxy.

Protocol details
----------------

* TLS stack: rustls with the aws-lc-rs crypto provider (see
  :doc:`../adr/0004-tls-post-quantum`).
* Protocol: TLS 1.3 only, unless ``allow_tls12`` is set.
* Key exchange, in order of preference:

  1. ``X25519MLKEM768``: hybrid of ML-KEM-768 (FIPS 203) and X25519. Traffic
     recorded today cannot be decrypted later by a quantum computer, and the
     connection is never weaker than classic X25519.
  2. ``X25519``, ``secp256r1``, ``secp384r1`` for clients without
     post-quantum support.

* ALPN: ``h2`` and ``http/1.1``.
* Every HTTPS response carries ``Strict-Transport-Security:
  max-age=31536000``.

Current browsers (Chrome, Edge and Firefox since 2024/2025) negotiate
``X25519MLKEM768`` automatically. To check from the command line with an
OpenSSL 3.5 or newer client:

.. code-block:: sh

   openssl s_client -connect lutshark.example:8443 -groups X25519MLKEM768 </dev/null \
       | grep -i 'negotiated\|group'

``lutshark check-config`` loads the certificate and key, so a broken TLS
setup is reported before the server is started.
