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

   * **Projects**: every repository of the server, with its latest commit
     and number of tags.
   * **Symbols**: search results for the text in the search box.
   * **Coverage** (``auditor`` and ``admin``): per-file status of the
     indexed commit with counts and reasons.
   * **About**: version, commit and the link to the source code of the
     running build.

Footer
   Every page links to the exact source code of the running version, as the
   AGPL requires.

Browsing source code
--------------------

Open a project to browse its files, like in Bootlin Elixir. The URL names
the project, the version and the path, for example
``/p/neorv32-setups/latest/source/quartus/de0-nano-test-setup/create_project.tcl``,
so links can be shared. The version selector switches between ``latest``
(the current commit of the default branch) and every tag while staying on
the same file. Line numbers are links: ``#L42`` jumps to and highlights
line 42. Files are always shown as plain text; binary files are not shown.

Auditors also get a *Coverage of this version* link that lists what the
indexer did with every file of that commit.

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
