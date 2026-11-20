.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Web interface
=============

The interface is server-rendered and works without JavaScript.

Layout
------

Top bar
   The lutshark logo (back to the start page), the symbol search box, the
   day/night switch and the signed-in user with a log-out button.

Sidebar
   Only the pages your role may open:

   * **Symbols**: search results for the text in the search box.
   * **Coverage** (``auditor`` and ``admin``): per-file status of the
     indexed commit with counts and reasons.
   * **About**: version, commit and the link to the source code of the
     running build.

Footer
   Every page links to the exact source code of the running version, as the
   AGPL requires.

Searching
---------

Type part of a name in the search box and press Enter. Matching is
case-insensitive and finds the text anywhere in the name. Each result shows
the name, its location as ``file:line:column``, its kind and its language.

Day and night themes
--------------------

The sun/moon button in the top bar switches between the day and night
themes. The choice is stored in a cookie (``lutshark_theme``) for one year.
Without a choice, the interface follows the operating system setting.

Signing in
----------

When the server runs with ``auth.mode = "local"``, you sign in with a user
name and password. After several failed attempts for the same user name or
from the same address, further attempts are refused for a while (the page
says how long); the lockout grows with repeated failures. Sessions end after
the configured lifetime or when you log out.
