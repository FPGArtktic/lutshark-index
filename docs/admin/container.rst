.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Container image
===============

The ``Containerfile`` builds a small image with the ``lutshark`` binary, the
licence files and a default configuration. The server runs as an
unprivileged user on a read-only root file system and needs no network
access other than the listening socket.

Building
--------

.. code-block:: sh

   podman build --format docker -t lutshark-index \
       --build-arg LUTSHARK_BUILD_COMMIT="$(git rev-parse HEAD)" .

``LUTSHARK_BUILD_COMMIT`` is embedded in the binary and shown in the page
footer and ``/api/v1/about`` (AGPL section 13). Without it, the build tries
``git rev-parse HEAD`` and falls back to ``unknown``.

Running
-------

.. code-block:: sh

   podman run --rm --name lutshark \
       --read-only --cap-drop=ALL --security-opt=no-new-privileges \
       -p 127.0.0.1:8080:8080 \
       -v ./lutshark.toml:/etc/lutshark/lutshark.toml:ro,Z \
       lutshark-index

The image listens on ``0.0.0.0:8080`` inside the container. Publish the
port on loopback only unless authentication is enabled.

The indexer never needs network access. Once indexing jobs run inside the
container (planned), run those containers with ``--network=none`` and
mount the repository to be indexed read-only:

.. code-block:: sh

   podman run --rm --network=none --read-only --cap-drop=ALL \
       -v /srv/repos/project.git:/repo:ro,Z lutshark-index ...

HTTPS in the container
----------------------

Mount the certificate and key read-only and point ``[server.tls]`` at them:

.. code-block:: sh

   podman run --rm --read-only --cap-drop=ALL \
       -p 8443:8443 \
       -v ./lutshark.toml:/etc/lutshark/lutshark.toml:ro,Z \
       -v ./tls:/etc/lutshark/tls:ro,Z \
       lutshark-index

Licence files
-------------

The image contains ``/usr/share/doc/lutshark/LICENSE``, ``NOTICE`` and
``COMMERCIAL.md``. The source of the exact build is linked from every page.
