.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Security bugs
=============

lutshark-index is used for security audits and processes hostile input:
the repositories it indexes may have been prepared by an attacker.
Security bugs are therefore taken seriously and handled privately until
a fix is available. This document describes how to report them.

Reporting
---------

**Never report a security vulnerability in a public issue, pull request
or discussion.**

Report it privately through GitHub Security Advisories:

1. Open https://github.com/FPGArtktic/lutshark-index.
2. Go to the **Security** tab.
3. Choose **Report a vulnerability** and fill in the form.

The report is visible only to you and the maintainers. If you cannot use
GitHub, contact a maintainer listed in ``MAINTAINERS`` directly and ask
for a private channel, without including details of the vulnerability
in the first message.

What to include
---------------

A good report lets the maintainers reproduce the problem without
guessing:

- the affected version: git commit of ``main`` or the container image,
  as shown in the page footer or ``/api/v1/about``;
- the configuration relevant to the problem (auth mode, TLS, bind
  address), with secrets removed;
- the component involved, if known (for example Tcl sandbox, web server,
  authentication);
- a minimal reproducer: an indexed repository or file, an HTTP request,
  or a sequence of steps;
- the impact as you understand it: what an attacker controls and what
  they gain;
- whether and when you intend to publish, and how you want to be
  credited.

Do not send exploits that affect systems other than your own test setup.

Scope
-----

Examples of issues that are security bugs:

- **Tcl sandbox escape**: content of an indexed SDC, Tcl, QSF or
  ``_hw.tcl`` file that executes commands outside the allow-list, reads
  or writes files outside the read-only source root, opens network
  connections, starts processes, or exceeds the time and memory limits
  without being stopped.
- **Authentication or authorisation bypass**: access without login in
  mode ``local``, privileges above the configured role, session fixation
  or theft, bypass of the failed-login limit.
- **Cross-site scripting** or other HTML/JavaScript injection, for
  example through file names, identifiers or source code from an indexed
  repository.
- **Path traversal** from indexed repositories: symbolic links,
  ``include`` directives, ``..`` components or Tcl commands that make the
  indexer or the web server read or show files outside the repository.
- **TLS misconfiguration**: weaker protocol versions or key exchange
  than documented, certificate handling errors, missing HSTS on HTTPS
  responses.
- **Network access** at index or serve time, which the design forbids.
- **Denial of service** by a small input that makes indexing or the
  server use unbounded time or memory.

Wrong cross-references that are presented with a confidence level that
is too high are correctness bugs with security impact for audits.
Report them privately as well if they can be triggered deliberately by
crafted input; otherwise a public issue is fine.

Out of scope: vulnerabilities in a deployment that disables documented
protections (for example ``allow_anonymous_admin = true`` on a public
address), and findings in third-party dependencies that are already
public; report those upstream.

Coordinated disclosure
----------------------

- The maintainers acknowledge the report, assess it and keep the
  reporter informed about progress.
- The fix is developed privately, in the GitHub advisory's temporary
  private fork, and reviewed like any other change, including the two
  approvals required for ``lutshark-tcl`` and ``lutshark-auth``
  (:doc:`review`).
- The embargo lasts until a fix is available and **at most 90 days**
  from the report. The reporter and the maintainers may agree on a
  shorter period; a longer one only in exceptional cases and only with
  the reporter's agreement.
- On release, the fix is merged to ``main`` and the advisory is
  published, with a CVE where appropriate and credit to the reporter
  unless they prefer to stay anonymous.

The commit message of a security fix does not need to describe the
exploit, but it carries the usual ``Fixes:`` trailer
(:doc:`submitting-patches`).

Supported versions
------------------

lutshark-index is pre-1.0. Only the ``main`` branch is supported;
security fixes are made there and nowhere else.
