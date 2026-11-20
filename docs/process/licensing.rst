.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Licensing
=========

This document describes the licences under which lutshark-index is
distributed and the rules that follow from them for contributors. The
legal texts are ``LICENSE``, ``COMMERCIAL.md`` and ``CLA.md`` in the
repository root; they take precedence over this summary. Changing any of
them, an SPDX identifier, the dependency licence allow-list or the AGPL
source link requires explicit approval by the copyright holder.

Dual licensing
--------------

lutshark-index is dual-licensed:

1. **GNU Affero General Public License v3.0 only** (``AGPL-3.0-only``),
   the full text of which is in ``LICENSE``; and
2. a **commercial licence** granted by the copyright holder, described
   in ``COMMERCIAL.md``.

The commercial licence is only needed by those who want to use, modify or
distribute lutshark-index without the obligations of the AGPL, for
example to run a modified version as a network service without
publishing its source code, to integrate it into a proprietary product
or appliance, or to distribute it under terms the AGPL does not permit.
Anyone who can comply with the AGPL does not need a commercial licence.

A commercial licence is requested by opening an issue titled
"Commercial licence request" in the project repository (without
confidential details) or by contacting the copyright holder listed in
``MAINTAINERS`` directly. Terms and prices are agreed individually and
are not published in the repository.

The copyright holder is the ``M:`` of the ``LUTSHARK MODEL`` entry in
``MAINTAINERS`` (:doc:`maintainers`). Dual licensing is only possible
because every external contribution comes with a signed CLA
(:doc:`cla`).

Non-commercial use by public and open-source bodies
---------------------------------------------------

It is the copyright holder's policy to grant the commercial licence free
of charge, for non-commercial use, to:

- fully open-source projects, worldwide;
- universities and other academic institutions, worldwide;
- state administration, military organisations and national security
  authorities belonging to the Republic of Poland.

State administration, military organisations and national security
authorities of other countries may request the commercial licence on
the usual terms.

This is a statement of the copyright holder's licensing policy. It is
**not** an additional term or restriction of the AGPL, and it does not
change the rights of anyone who receives lutshark-index under the AGPL.
It must never be added to ``LICENSE``: the AGPL does not permit further
restrictions on its recipients (sections 7 and 10).

AGPL section 13: source for network users
-----------------------------------------

Users who interact with lutshark-index over a network are entitled to
its Corresponding Source. The web UI therefore links to the source of
the exact running version:

- every page footer and the ``/api/v1/about`` endpoint show the version,
  the git commit the binary was built from and a link to the source of
  that commit;
- the repository URL is configurable as ``server.source_url``, so that a
  modified deployment points to its own published source; the commit is
  embedded at build time;
- the link must never be removed or hidden, in any configuration. A
  change that removes or weakens it is not accepted.

Anyone who runs a modified version as a network service must set
``server.source_url`` to a location where that modified source is
available, or hold a commercial licence.

Dependency licences
-------------------

Every Rust dependency, direct or transitive, must be under a licence
that is both compatible with AGPL-3.0 and usable in the commercial
build. ``deny.toml`` allows exactly:

- ``MIT``
- ``Apache-2.0``
- ``BSD-2-Clause``
- ``BSD-3-Clause``
- ``ISC``
- ``Zlib``
- ``Unicode-3.0``
- ``MPL-2.0``

Dependencies under GPL, LGPL or AGPL are denied. They would be
compatible with the AGPL release, but they would block the commercial
licence. The same applies to code copied from other projects.

``cargo deny check`` enforces the allow-list in CI. Any exception, and
any change to the allow-list, requires an ADR in ``docs/adr/``. Every
new dependency is justified in its commit message, including its licence
(:doc:`submitting-patches`).

External tools
--------------

Tools that lutshark-index runs as separate processes are not linked into
it and are therefore not subject to the dependency allow-list. Their
licences are recorded in ``docs/admin/third-party.rst``. Adding a new
external process requires maintainer approval.

Container images ship ``LICENSE``, ``NOTICE`` (third-party attributions)
and the source URL.

SPDX headers
------------

Every file in the repository starts with an SPDX licence identifier and
a copyright line. ``scripts/checkpatch.sh headers`` checks them in the
first lines of every tracked file of the relevant types; only licence
texts and generated files such as ``LICENSE``, ``NOTICE`` and
``Cargo.lock`` are exempt.

Rust:

.. code-block:: rust

   // SPDX-License-Identifier: AGPL-3.0-only
   // SPDX-FileCopyrightText: 2026 <copyright holder>

CSS:

.. code-block:: css

   /* SPDX-License-Identifier: AGPL-3.0-only */
   /* SPDX-FileCopyrightText: 2026 <copyright holder> */

TOML, YAML, shell, Python, ``Containerfile``, ``MAINTAINERS``:

.. code-block:: sh

   # SPDX-License-Identifier: AGPL-3.0-only
   # SPDX-FileCopyrightText: 2026 <copyright holder>

reStructuredText:

.. code-block:: rst

   .. SPDX-License-Identifier: AGPL-3.0-only
   .. SPDX-FileCopyrightText: 2026 <copyright holder>

Markdown:

.. code-block:: html

   <!-- SPDX-License-Identifier: AGPL-3.0-only -->
   <!-- SPDX-FileCopyrightText: 2026 <copyright holder> -->

The workspace ``Cargo.toml`` sets ``license = "AGPL-3.0-only"`` for all
crates.
