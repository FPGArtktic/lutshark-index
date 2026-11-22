.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Deployment with containers and upgrades
=======================================

The image is stateless. Everything that must survive an upgrade lives
outside it:

================================  ===========  ==========================================
Path in the container             Mount        Contents
================================  ===========  ==========================================
``/etc/lutshark/lutshark.toml``   read-only    configuration (part of your deployment)
``/var/lib/lutshark``             read-write   data: ``users.toml`` (accounts) and
                                               ``index.sqlite3`` (the index)
``/srv/lutshark/repos``           read-only    git repositories to index
``/etc/lutshark/tls``             read-only    certificate and key, if HTTPS is enabled
================================  ===========  ==========================================

Replacing the container therefore never touches accounts, configuration
or repositories.

Images
------

Images are published to GitHub Container Registry:

``ghcr.io/fpgartktic/lutshark-index:X.Y.Z``
   A release. Pin this in production.
``:X.Y`` and ``:latest``
   Newest release of a series / overall.
``:edge``
   Current ``main``; for testing only.

Every image carries the git commit it was built from (label
``org.opencontainers.image.revision``, page footer, ``/api/v1/about``).

First start with Compose
------------------------

The repository contains ``compose.yaml`` and ``deploy/lutshark.toml``
(local accounts kept in the data volume):

.. code-block:: sh

   docker compose up -d            # or: podman compose up -d
   printf '%s\n' 'a long passphrase' | docker compose exec -T lutshark \
       lutshark user --config /etc/lutshark/lutshark.toml add admin --role admin

The container runs as uid 65532 with a read-only root file system, all
capabilities dropped and ``no-new-privileges``. Its health check runs
``lutshark healthcheck`` and is defined in the image only; when building
with Podman use ``--format docker`` (``podman compose
--podman-build-args="--format docker" build``), because the OCI image
format drops ``HEALTHCHECK``. :doc:`installation` walks through the whole
first start.

Upgrading
---------

1. **Read the release notes** for configuration changes.

2. **Back up the data volume** (accounts, the index and the review
   comments, which cannot be rebuilt):

   .. code-block:: sh

      docker run --rm -v lutshark_lutshark-data:/data:ro -v "$PWD":/backup \
          docker.io/library/busybox tar czf /backup/lutshark-data-$(date +%F).tar.gz -C /data .

3. **Check the configuration with the new image** before switching:

   .. code-block:: sh

      docker pull ghcr.io/fpgartktic/lutshark-index:X.Y.Z
      docker run --rm -v ./deploy/lutshark.toml:/etc/lutshark/lutshark.toml:ro \
          -v lutshark_lutshark-data:/var/lib/lutshark:ro \
          ghcr.io/fpgartktic/lutshark-index:X.Y.Z check-config --config /etc/lutshark/lutshark.toml

   This loads the users file and the TLS files exactly as the server will.

4. **Switch**: set the new tag in ``compose.yaml`` (or use ``:latest``) and

   .. code-block:: sh

      docker compose pull && docker compose up -d

5. **Verify**: ``docker compose ps`` shows the container healthy, and the
   page footer shows the new version and commit.

Rollback: set the previous tag and run ``docker compose up -d`` again. If
a release migrated the data volume, restore the backup from step 2 first;
release notes say when that is the case. An older image refuses to open a
database whose schema a newer one has migrated (it never modifies it), so
a forgotten restore shows up as a clear start-up error, not as damage.

What an upgrade does and does not keep
--------------------------------------

Kept
   Accounts (``users.toml``), configuration, repositories, the review
   comments and the index database. The index of every commit records the build that produced
   it; after an upgrade each commit is indexed again the first time it is
   needed, so that no page shows results of an older indexer.

Not kept
   Login sessions live in memory, so users sign in again after a restart.
   Failed-login counters are reset.

Compatibility promises
----------------------

* Configuration: unknown keys are rejected so that typos are not ignored.
  Therefore keys are never removed or renamed within a major version; a
  deprecated key keeps working and logs a warning for at least one minor
  release.
* Users file: the format only gains optional fields within a major
  version. Older servers reject files with fields they do not know, so
  roll back the data volume together with the image.
* Data in ``/var/lib/lutshark`` that needs a format change is migrated
  automatically on start, and the release notes announce it. The SQLite
  schema version is stored in the database (``PRAGMA user_version``);
  every migration runs in its own transaction, so an interrupted start
  leaves the previous version intact.
