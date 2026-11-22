.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Review comments
===============

An evaluation team discusses the code where it is: comments are attached
to a line or a range of lines of a file at one commit, like comments in a
word processor. Every comment, edit, deletion, resolution and reopening is
kept with its author and time; nothing is ever removed.

Comments are visible to the roles ``auditor`` and ``admin`` (permission
``view_comments``) and written by the same roles (permission ``comment``).
Viewers see neither the comments nor the controls: comments of an
evaluation may describe vulnerabilities before they are fixed. See
:doc:`../admin/authentication` for comments without login.

.. figure:: ../_static/screenshots/comments-file.png
   :alt: blinky_top.v in the latest version: commented lines marked, the
         thread on line 12 written at v1.1 with its finding, three comments
         and the reply button
   :width: 100%

   A thread below the lines it is about. Commented lines are highlighted
   in the code; the bar above it lists the threads of the file.

Writing a comment
-----------------

1. Open the file in the version you are reviewing (or the diff of a
   change: its right-hand line numbers carry the same **+**).
2. Click the **+** next to a line number (faint on every line, full colour
   under the pointer). A form opens below the line, with the file, the line
   range and the commit it will be anchored to; change *to* for a range.
3. Write the comment and click **Comment**.

The comment is anchored to the commit you were looking at, even if you
opened the file through ``latest`` or a branch: the form carries the
commit id, so a branch that moves while you type does not change what you
commented on. The text of the commented lines is stored with it.

Comments are plain text: line breaks are kept, nothing is interpreted as
HTML or Markdown.

.. figure:: ../_static/screenshots/comments-new.png
   :alt: New comment form below lines 12 to 14 with the line range, the
         commit and a text box
   :width: 100%

   A new thread on lines 12 to 14.

Replying, resolving, editing
----------------------------

Each thread has a reply box and a **Resolve** button; a resolved thread is
shown collapsed and greyed, and **Reopen** opens it again. Anyone with the
``comment`` permission may reply, resolve and reopen.

**Edit or delete** under a comment is offered to its author only. An edit
keeps every earlier text: *History* under the comment lists all versions
with author and time. A deleted comment is replaced by *Comment deleted by
… on …*; its texts stay in the history.

.. graphviz::
   :caption: Life of a thread. Every arrow is a stored event with author
             and time; events are never changed or removed.
   :alt: State diagram: a thread is opened, replies and edits keep it open,
         resolve and reopen switch between open and resolved.

   digraph thread {
     rankdir=LR;
     start [shape=point, width=.12];
     open [label="Open", fillcolor="#e5f0fb", color="#1a73c8"];
     done [label="Resolved", fillcolor="#f8fafb", color="#8d97a1"];
     start -> open [label="first comment"];
     open -> open [label="reply, edit,\ndelete a comment"];
     open -> done [label="resolve"];
     done -> open [label="reopen"];
     done -> done [label="reply, edit"];
   }

Comments on other versions
--------------------------

A thread belongs to the commit it was written on. On any other version of
the file it is shown in place only if its lines are still **exactly** the
same text at the **same** line numbers; the badge *from abc1234* then
links to the original commit.

If the lines changed, moved or are gone, the thread is listed under
**Outdated comments** below the file, with the text it was written on.
lutshark never moves a comment to a line that merely looks similar: an
auditor must be able to trust that a comment refers to the code shown
next to it.

.. figure:: ../_static/screenshots/comments-outdated.png
   :alt: blinky.sdc in the latest version: the commented line changed from
         20.000 to 16.000, so the thread is listed under Outdated comments
   :width: 100%

   The clock period on line 6 changed after the comment was written: the
   thread is listed below the file with the text it was about.

.. graphviz::
   :caption: Where a thread written on commit A is shown when commit B is
             open.
   :alt: Decision: same commit or same text at the same lines places the
         thread on the lines; otherwise it is listed as outdated.

   digraph place {
     rankdir=LR;
     q [label="Lines start..end of B\nequal the stored text?", shape=diamond, style=filled, fillcolor="#fdf0dc", color="#b26a00"];
     on [label="Shown on the lines\n(badge: from A)", fillcolor="#e8f5ee", color="#1d8a4e"];
     out [label="Listed under\nOutdated comments", fillcolor="#fbe9eb", color="#c62f3b"];
     q -> on [label="yes"];
     q -> out [label="no"];
   }

Rendered Markdown, the evaluated Tcl view and image previews have no line
numbers; they show how many threads the file has and link to the source
view, where the threads are.

All comments of a project
-------------------------

**Security Evaluation Comments** in the toolbar of every project page (or
``/p/<project>/comments``) lists the threads of the project by file, with
the commented lines, the commit and the author, sorted by line within
each file. The tabs show open, resolved or all threads; replying (behind
*Reply…*) and resolving work here too.

.. figure:: ../_static/screenshots/comments-list.png
   :alt: Project comment list with Open, Resolved and All tabs and threads
         grouped by file, each with the commented code
   :width: 100%

   All open threads of a project.

The same data, with the complete event history of every thread, is
available as JSON from ``/api/v1/comments`` (see :doc:`api`).

Where comments are stored
-------------------------

With ``[storage] path`` set, comments are kept in the SQLite database in
the data volume and survive restarts and upgrades. Unlike the index they
cannot be rebuilt from the repositories, so back the volume up (see
:doc:`../admin/upgrading`). Without a storage path they are kept in memory
and lost on restart; the server logs a warning at start.
