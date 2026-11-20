.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Contributor Licence Agreement
=============================

Every external contribution to lutshark-index is accepted only under a
signed Contributor Licence Agreement (CLA). The agreement itself is
``CLA.md`` in the repository root (version 1.0); this document explains
why it exists and how it is signed. If this document and ``CLA.md``
disagree, ``CLA.md`` is the agreement.

Why a CLA
---------

lutshark-index is dual-licensed (:doc:`licensing`): publicly under
``AGPL-3.0-only`` and under a commercial licence offered by the
copyright holder. The copyright holder can only offer the commercial
licence for code it is allowed to relicense. Without a CLA, a single
contribution under AGPL-3.0 alone would make the commercial licence
impossible for every release that contains it.

The CLA:

- leaves the copyright in your contribution with you;
- grants the copyright holder (the ``M:`` of ``LUTSHARK MODEL`` in
  ``MAINTAINERS``) and recipients of the software a licence to
  distribute your contribution under the AGPL **and** under other terms,
  including the commercial licence;
- grants a patent licence for claims that your contribution necessarily
  infringes;
- commits the copyright holder to keep every accepted contribution
  available under the AGPL (or a later version of the GNU AGPL) as long
  as the project is distributed.

Read ``CLA.md`` in full before signing.

How to sign
-----------

Individuals
~~~~~~~~~~~

Add a comment to your pull request containing exactly:

.. code-block:: text

   I have read the CLA (version 1.0) and I hereby sign it.

The comment must come from the GitHub account that authored the commits.
You sign once; the signature covers all your later contributions under
the same version of the CLA. If the CLA version changes, you are asked
to sign the new version on your next pull request.

Corporations
~~~~~~~~~~~~

If your employer has rights to the intellectual property you create,
either you have its permission to contribute on its behalf, or the
employer signs the corporate version of the agreement. For the corporate
version, an authorised representative sends a signed copy of
``CLA.md`` to the copyright holder, listing the GitHub accounts it
covers. Contributions from those accounts are accepted once the signed
copy has been received.

The CLA does not replace the DCO
--------------------------------

The CLA and the Developer Certificate of Origin answer different
questions and both are required:

- the **CLA** is signed once and grants the copyright holder the right
  to relicense your contributions;
- the **DCO** ``Signed-off-by:`` line is added to **every commit** and
  certifies that you have the right to submit that particular change
  (:doc:`submitting-patches`).

A pull request without a signed CLA, or with a commit without a valid
``Signed-off-by:``, is not merged.

Maintainers
-----------

The copyright holder does not sign the CLA for their own contributions.
The pull request template has an "I am a maintainer" check box for this
case.

Third-party material
--------------------

By signing you represent that each contribution is your own work or
that you have the right to submit it, and that you identify any
third-party material and its licence. In practice: state the origin and
licence of copied code in the commit message, and do not submit code
under GPL, LGPL or AGPL, proprietary IP cores or vendor-generated files
(:doc:`licensing`).
