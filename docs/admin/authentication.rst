.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Authentication and roles
========================

Modes
-----

``auth.mode = "none"``
   No login. Every request is served as an anonymous principal with
   ``anonymous_role`` (default ``viewer``). Intended for a single auditor on
   a workstation, bound to loopback. Granting ``admin`` this way requires
   ``allow_anonymous_admin = true``; the server logs a warning if this mode
   listens on a non-loopback address.

``auth.mode = "local"``
   Login form with users from the configuration and server-side sessions.

Roles and permissions
---------------------

Handlers check permissions, never role names.

========================  ========  =========  =======
Permission                viewer    auditor    admin
========================  ========  =========  =======
``browse``                yes       yes        yes
``search``                yes       yes        yes
``view_coverage``         no        yes        yes
``view_unresolved``       no        yes        yes
``view_comments``         no        yes        yes
``comment``               no        yes        yes
``manage_index``          no        no         yes
========================  ========  =========  =======

Review comments (:doc:`/user/comments`) are not visible to viewers: an
evaluation team's comments may describe vulnerabilities before they are
fixed. In mode ``none`` comments can be written only if
``anonymous_role`` is ``auditor`` or ``admin``; they are then recorded
without an author and shown as *anonymous (no login)*, so a deployment
whose comments must be attributable uses mode ``local``. In mode ``none``
the comment list, the comment bar of the file view, the finding page and
the report form say so, and every report (PDF, Markdown, printable page)
carries an *Attribution* row stating that its content cannot be
attributed to a person.

.. graphviz::
   :caption: How a request is authorised.
   :alt: Flow from a request through the session cookie or anonymous role
         to a role, a permission check and the handler.

   digraph authz {
     rankdir=LR;
     req [label="Request", fillcolor="#fdf0dc", color="#b26a00"];
     mode [label="auth.mode", shape=diamond, style=filled];
     anon [label="anonymous_role\n(default viewer)"];
     sess [label="Session cookie\nlutshark_session"];
     user [label="User and role\nre-checked against\nthe users file"];
     perm [label="Permission\nrequired by the handler", shape=diamond, style=filled];
     ok [label="Page / API answer", fillcolor="#e8f5ee", color="#1d8a4e"];
     deny [label="Login page or 403", fillcolor="#fbe9eb", color="#c62f3b"];
     req -> mode;
     mode -> anon [label="none"];
     mode -> sess [label="local"];
     sess -> user [label="valid"];
     sess -> deny [label="missing or expired"];
     anon -> perm; user -> perm;
     perm -> ok [label="role has it"];
     perm -> deny [label="role lacks it"];
   }

Users and passwords
-------------------

Passwords are stored only as Argon2id hashes in PHC string format. Create a
hash with:

.. code-block:: sh

   printf '%s\n' 'a long passphrase' | lutshark hash-password

and add the user:

.. code-block:: toml

   [[auth.users]]
   name = "alice"
   password_hash = "$argon2id$v=19$m=65536,t=3,p=4$..."
   role = "auditor"

Details:

* New hashes use the RFC 9106 second recommended parameter set: 64 MiB of
  memory, 3 passes, 4 lanes, a 16-byte random salt from the operating
  system.
* The configuration check rejects hashes of other algorithms and Argon2id
  hashes below the OWASP minimum (19 MiB, 2 passes).
* ``hash-password`` requires at least 12 characters. Passwords longer than
  1024 bytes are rejected before hashing.
* Unknown user names cost the same Argon2 work as known ones and produce
  the same error, so responses do not reveal which accounts exist.

Accounts in a users file
------------------------

In a container the configuration belongs to the deployment while accounts
are data. Point ``auth.users_file`` at a file in the data volume and manage
it with ``lutshark user``:

.. code-block:: toml

   [auth]
   mode = "local"
   users_file = "/var/lib/lutshark/users.toml"

.. code-block:: sh

   printf '%s\n' 'a long passphrase' | lutshark user --config lutshark.toml add alice --role auditor
   printf '%s\n' 'a new passphrase'  | lutshark user --config lutshark.toml passwd alice
   lutshark user --config lutshark.toml set-role alice admin
   lutshark user --config lutshark.toml del alice
   lutshark user --config lutshark.toml list

The server re-reads the file when it changes; no restart is needed.
Deleting a user or changing a password ends that user's sessions
immediately, and a role change applies to live sessions. If the file is
unreadable or invalid, the server logs an error and keeps the previous
accounts. Writes are atomic and the file is created with mode ``0600``.

Users may also be listed inline as ``[[auth.users]]``; those can only be
changed by editing the configuration. Names must be unique across both.

Sessions
--------

A successful login creates a session identified by 256 random bits. The
cookie ``lutshark_session`` is ``HttpOnly``, ``SameSite=Strict``,
``Path=/`` and, unless ``cookie_secure = false``, ``Secure``. Sessions live
in memory: they expire after ``session_ttl_secs`` and are lost on restart.
Logging out deletes the session on the server.

Failed-login limits
-------------------

Failed logins are counted per user name and per client address:

.. code-block:: toml

   [auth.login_limit]
   max_failures_per_user = 5
   max_failures_per_address = 20
   window_secs = 900
   lockout_secs = 60
   max_lockout_secs = 900

When either counter reaches its limit within ``window_secs``, that user
name or address is locked for ``lockout_secs``; every further lockout
doubles, up to ``max_lockout_secs``. During a lockout the password is not
checked at all and the server answers ``429 Too Many Requests`` with
``Retry-After``. A successful login clears the user-name counter but not
the address counter.

Behind a reverse proxy every client appears with the proxy's address, so
the per-address limit applies to all clients together; raise
``max_failures_per_address`` accordingly.
