.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Installation, step by step
==========================

This page takes a Linux host from nothing to a running lutshark-index with
login, roles and your repositories. Every step links to the page with the
details. It uses Compose because one file then holds the whole
deployment; the plain ``podman run`` equivalent is in :doc:`container`.

There is **no default account and no default password**. In ``local``
mode the server refuses to start without an accounts source, and the
first administrator is created in step 6.

1. Requirements
---------------

* Linux with Podman 4 or newer and ``podman-compose``, or Docker with the
  Compose plugin. The commands below use ``docker compose``; with Podman
  write ``podman compose`` instead.
* ``git`` on the host.
* For building the image: about 4 GB of RAM and 5 GB of disk; the build
  downloads the Rust toolchain and crates, so it needs network access.
  The running server needs none.

2. Get the source
-----------------

.. code-block:: sh

   git clone https://github.com/FPGArtktic/lutshark-index.git
   cd lutshark-index
   git checkout <tag>        # a release tag, or stay on main

3. Build the image
------------------

.. code-block:: sh

   export LUTSHARK_BUILD_COMMIT="$(git rev-parse HEAD)"
   docker compose build
   # Podman:
   podman compose --podman-build-args="--format docker" build

The commit is embedded in the binary: the footer of every page and
``/api/v1/about`` link to the source of exactly this build, as the AGPL
(section 13) requires. Without the variable the footer says ``unknown``
and links to the repository only. Podman needs ``--format docker``
because its default image format drops the ``HEALTHCHECK``; the health
check is defined in the image only (see Troubleshooting). The build takes
a few minutes.

If you run a modified version, publish your source and set
``server.source_url`` (step 5) to it: users of the web interface are
entitled to the source of what they use.

4. Put the repositories in place
--------------------------------

Every git repository in ``./repos`` becomes a project; bare clones are
enough:

.. code-block:: sh

   mkdir -p repos
   git clone --mirror https://example.org/fpga/board-a.git repos/board-a.git

The directory is mounted read-only. The server reads git objects only
and never runs anything from a repository (hooks, filters, Tcl outside
its sandbox). To follow new commits and tags, update the clones from the
host, for example with a cron job:

.. code-block:: sh

   */15 * * * * cd /srv/lutshark-index/repos && for r in *.git; do git -C "$r" fetch --prune --tags -q; done

New repositories, tags and commits appear within ``scan_interval_secs``
(60 s by default), without a restart. See :doc:`repositories`.

5. Review the configuration
---------------------------

``deploy/lutshark.toml`` is mounted read-only as the configuration. The
shipped file already sets login with roles (``mode = "local"``),
accounts in the data volume and the index in SQLite in the data volume.
Check three things:

``cookie_secure = true``
   Browsers send the session cookie only over HTTPS, or to
   ``localhost``. Keep it with HTTPS (step 7). For a first test from
   the same machine over ``http://localhost`` it works as is.
``server.source_url``
   The repository of the source you run (see step 3).
``tmpfs: /tmp``
   ``compose.yaml`` gives the read-only container a small ``/tmp``: the
   Verilog frontend writes the files of a commit there for slang. Keep it.
Port
   ``compose.yaml`` publishes ``127.0.0.1:8080``. Change the left-hand
   side of ``ports:`` if 8080 is taken, for example
   ``"127.0.0.1:8090:8080"``. Publish on a public address only together
   with HTTPS.

All settings are described in :doc:`configuration` and
:doc:`authentication`.

6. Start and create the first administrator
-------------------------------------------

.. code-block:: sh

   docker compose up -d
   docker compose ps                 # wait for "healthy" (about 30 s)
   docker compose logs lutshark      # repositories found, warnings

   printf '%s\n' 'a long passphrase' | docker compose exec -T lutshark \
       lutshark user --config /etc/lutshark/lutshark.toml add admin --role admin

Passwords need at least 12 characters; they are stored as Argon2id
hashes in ``/var/lib/lutshark/users.toml`` in the data volume. Add the
team the same way:

.. code-block:: sh

   printf '%s\n' 'another passphrase' | docker compose exec -T lutshark \
       lutshark user --config /etc/lutshark/lutshark.toml add alice --role auditor

Roles: ``viewer`` browses and searches; ``auditor`` also sees the index
completeness, reads and writes review comments and findings and creates
reports; ``admin`` additionally holds ``manage_index``, reserved for
managing indexing runs (the web interface has no such page yet). The full
table is in :doc:`authentication`. ``lutshark user ... list``,
``passwd``, ``set-role`` and ``del`` manage the accounts; changes apply
without a restart.

Open ``http://localhost:8080`` (or your port) and log in.

7. HTTPS
--------

For access from other machines, serve HTTPS, either from lutshark itself
or from a reverse proxy in front of it:

* Built in: put ``fullchain.pem`` and ``privkey.pem`` into
  ``deploy/tls``, uncomment the ``deploy/tls`` volume in ``compose.yaml``
  and ``[server.tls]`` in ``deploy/lutshark.toml``. TLS 1.3 only, with a
  post-quantum key exchange; see :doc:`tls`.
* Reverse proxy: keep the port on ``127.0.0.1`` and let the proxy
  terminate TLS; ``cookie_secure`` stays ``true``.

Then restart: ``docker compose up -d``.

8. Check the result
-------------------

* *Projects* lists every repository with its language mix.
* *Index completeness* (auditor and admin) shows what was indexed per
  file; read it before relying on an empty result.
* *About* shows the version, the commit of the build and the frontends.

9. Back up and upgrade
----------------------

Everything that matters is in the data volume ``lutshark-data``: the
accounts, the review comments and findings, and the index (which can be
rebuilt from the repositories). Back it up with the server stopped:

.. code-block:: sh

   docker compose stop
   podman volume export lutshark-index_lutshark-data > lutshark-data.tar
   # Docker: docker run --rm -v lutshark-index_lutshark-data:/v:ro -v "$PWD":/b \
   #           busybox tar -cf /b/lutshark-data.tar -C /v .
   docker compose start

The volume name is the Compose project name (the directory name) plus
``_lutshark-data``; ``docker volume ls`` shows it.
Upgrading is ``git pull``, step 3 again and ``docker compose up -d``; the
schema is migrated automatically. See :doc:`upgrading`.

Troubleshooting
---------------

The login form accepts the password but shows the login page again
   The browser dropped the ``Secure`` session cookie because the page is
   served over plain HTTP from a host other than ``localhost``. Use HTTPS
   (step 7); setting ``cookie_secure = false`` is for tests only.
``mode "local" needs [[auth.users]] entries or auth.users_file``
   The configuration has no accounts source; the shipped file has one.
Port already in use
   Change the left-hand side of ``ports:`` in ``compose.yaml`` (step 5).
A repository does not appear
   It must be a git repository directly inside ``./repos`` and readable
   by uid 65532; ``docker compose logs lutshark`` names every directory
   it skipped and why, and so does the project list for auditors.
The footer says ``commit unknown``
   The image was built without ``LUTSHARK_BUILD_COMMIT`` (step 3).
``docker compose ps`` shows no health, or Podman reports *unhealthy*
   With Podman the image was built without ``--format docker`` (step 3)
   and has no ``HEALTHCHECK``. ``compose.yaml`` does not repeat the check
   on purpose: ``podman-compose`` up to 1.3 runs a compose health check
   through ``/bin/sh``, which the image does not contain, so it always
   failed. ``docker compose exec lutshark lutshark healthcheck --config
   /etc/lutshark/lutshark.toml`` runs the check by hand.
