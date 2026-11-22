.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Container image
===============

The ``Containerfile`` builds a small image with the ``lutshark`` binary, the
licence files and a default configuration. The server runs as an
unprivileged user on a read-only root file system and needs no network
access other than the listening socket.

.. graphviz::
   :caption: A deployment: the container sees its configuration, its data
             volume and the repositories, nothing else.
   :alt: Deployment diagram with the browser, the container and its three
         volumes, and a host job that updates the repositories.

   digraph deploy {
     rankdir=LR;
     browser [label="Browser\n(auditors)", fillcolor="#fdf0dc", color="#b26a00"];
     subgraph cluster_host {
       label="Host"; style="rounded,dashed"; color="#8d97a1";
       subgraph cluster_ct {
         label="Container: non-root, read-only root fs"; style="rounded"; color="#1a73c8";
         srv [label="lutshark serve\n:8080 HTTP or HTTPS"];
       }
       etc [label="/etc/lutshark\nconfig, users file, TLS key\n(read-only)", shape=folder];
       data [label="/var/lib/lutshark\ndata volume\n(kept on upgrade)", shape=folder, fillcolor="#e8f5ee", color="#1d8a4e"];
       repos [label="/srv/lutshark/repos\ngit repositories\n(read-only)", shape=folder];
       cron [label="git fetch --tags\n(cron job on the host)", style="rounded,dashed,filled", fillcolor="#f8fafb", color="#8d97a1"];
     }
     browser -> srv [label="TLS 1.3\nX25519MLKEM768"];
     srv -> etc; srv -> data; srv -> repos;
     cron -> repos [style=dashed];
   }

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
       --tmpfs /tmp:size=1g,mode=1777 \
       -p 127.0.0.1:8080:8080 \
       -v ./lutshark.toml:/etc/lutshark/lutshark.toml:ro,Z \
       lutshark-index

The root file system is read-only; ``/tmp`` is a small ``tmpfs`` because
the HDL frontends write files of a commit there, in private directories
they remove afterwards: for slang (ADR-0003) and for the VHDL libraries of
a Quartus project (ADR-0014). Without it these files are reported as
failed.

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
       --tmpfs /tmp:size=1g,mode=1777 \
       -p 8443:8443 \
       -v ./lutshark.toml:/etc/lutshark/lutshark.toml:ro,Z \
       -v ./tls:/etc/lutshark/tls:ro,Z \
       lutshark-index

Local demo
----------

``scripts/demo.sh`` builds the image, prepares example repositories in
``./demo/repos`` (``demo-blinky`` replayed from
``deploy/demo/demo-blinky/*.patch``, this repository, and five public
Quartus projects cloned from upstream) and runs the container read-only,
without capabilities, with ``deploy/demo/lutshark-demo.toml`` (no login,
role ``auditor``) and the port published on ``127.0.0.1`` only.
``scripts/demo.sh stop`` and ``scripts/demo.sh clean`` stop it and remove
its data. Environment variables ``ENGINE``, ``PORT``, ``IMAGE``,
``SKIP_BUILD``, ``NAME`` and ``VOLUME`` adjust it (see the script header).

Licence files
-------------

The image contains ``/usr/share/doc/lutshark/LICENSE``, ``NOTICE`` and
``COMMERCIAL.md``. The source of the exact build is linked from every page.
