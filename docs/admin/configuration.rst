.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Configuration
=============

The server reads one TOML file:

.. code-block:: sh

   lutshark serve --config /etc/lutshark/lutshark.toml
   lutshark check-config --config /etc/lutshark/lutshark.toml

``check-config`` parses the file, validates every value (including password
hashes and TLS files), prints warnings and exits non-zero on error. Unknown
keys are errors, so typos are not silently ignored. An annotated example is
in ``config/lutshark.example.toml``.

``[server]``
------------

``bind`` (default ``"127.0.0.1:8080"``)
   Address and port to listen on.

``source_url`` (default ``"https://github.com/FPGArtktic/lutshark-index"``)
   Public URL of the source repository of the running build. Every page
   footer and ``/api/v1/about`` link to ``<source_url>/tree/<commit>``, where
   ``<commit>`` is embedded at build time. This is how the server meets AGPL
   section 13; it must be an ``http(s)`` URL and cannot be disabled. If you
   run a modified version, point it at the repository holding your
   modifications.

``[server.tls]`` (optional)
   Serve HTTPS directly; see :doc:`tls`.

``[auth]``
----------

See :doc:`authentication` for the meaning of each mode.

``mode`` (default ``"none"``)
   ``"none"`` or ``"local"``.
``anonymous_role`` (default ``"viewer"``)
   Role of every request in mode ``none``.
``allow_anonymous_admin`` (default ``false``)
   Must be ``true`` to set ``anonymous_role = "admin"``.
``session_ttl_secs`` (default ``28800``)
   Session lifetime after login.
``cookie_secure`` (default ``true``)
   Mark the session cookie ``Secure``.
``[auth.login_limit]``
   Failed-login limits, see :doc:`authentication`.
``[[auth.users]]``
   ``name``, ``password_hash``, ``role`` per user.

``[repos]``
   The directory of git repositories to index, see :doc:`repositories`.

``[storage]``
-------------

``path`` (default: not set)
   Absolute path of the SQLite database that holds the index, for example
   ``"/var/lib/lutshark/index.sqlite3"``. The file is created if missing
   (readable by its owner only), and its schema is migrated automatically
   on start. A database written by a newer lutshark is refused and left
   unchanged. Without ``path`` the index is kept in memory and rebuilt on
   every start; the server warns about this when ``[repos]`` is set.

   ``check-config`` only checks that the directory exists; it never opens
   the database, so it cannot migrate it.

``[review]``
------------

``catalogue_dir`` (default: not set)
   Absolute path of a directory of additional criteria catalogues
   (``*.toml``), loaded at start next to the built-in CC 3.1 R5 and
   CC:2022, for example ``"/var/lib/lutshark/catalogues"``. A file that is
   not a valid catalogue, or reuses the key of another one, stops the
   server with the file name; ``check-config`` loads the catalogues the
   same way. See :doc:`catalogues`.

Logging
-------

Logs go to standard error. Set ``LUTSHARK_LOG`` to ``error``, ``warn``,
``info`` (default), ``debug`` or ``trace``. Passwords, password hashes,
session tokens and cookie values are never logged.

Startup warnings
----------------

The server warns (and ``check-config`` prints) when:

* ``auth.mode = "none"`` listens on a non-loopback address: everybody who
  can reach it gets ``anonymous_role``;
* ``cookie_secure = false`` in mode ``local``;
* mode ``local`` with ``Secure`` cookies is served over plain HTTP on a
  non-loopback address (browsers will not send the cookie unless a TLS
  proxy is in front);
* ``server.tls.allow_tls12 = true``;
* ``[repos]`` is set but ``[storage] path`` is not (the index is rebuilt
  on every start).
