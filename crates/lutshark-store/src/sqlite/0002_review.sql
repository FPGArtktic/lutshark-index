-- SPDX-License-Identifier: AGPL-3.0-only
-- SPDX-FileCopyrightText: 2026 Mateusz Okulanis
--
-- Schema version 2: review comments.
--
-- A thread is anchored to a line range of one file at one commit, with
-- the text of those lines there. Everything done to a thread is a row of
-- review_event; the current state is derived from the rows in id order.
-- Neither table is ever updated or deleted from (the triggers refuse
-- it), so review_event is the audit trail.
--
-- Commits are referenced by id only, not through a foreign key to
-- snapshot: the index of a commit can be forgotten and rebuilt, review
-- data cannot.

CREATE TABLE review_thread (
    id           INTEGER PRIMARY KEY,
    project      TEXT NOT NULL CHECK (project <> ''),
    commit_id    TEXT NOT NULL,
    path         TEXT NOT NULL,
    line_start   INTEGER NOT NULL CHECK (line_start >= 1),
    line_end     INTEGER NOT NULL CHECK (line_end >= line_start),
    excerpt      TEXT NOT NULL
);
CREATE INDEX review_thread_file ON review_thread (project, path);

CREATE TABLE review_event (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,  -- never reused
    thread_id    INTEGER NOT NULL REFERENCES review_thread (id),
    at           INTEGER NOT NULL,                   -- Unix seconds, UTC
    actor        TEXT,                               -- NULL: anonymous (auth mode none)
    action       TEXT NOT NULL CHECK (action IN
                     ('comment', 'edit', 'delete', 'resolve', 'reopen')),
    comment_id   INTEGER REFERENCES review_event (id),
    body         TEXT,
    CHECK ((action IN ('edit', 'delete')) = (comment_id IS NOT NULL)),
    CHECK ((action IN ('comment', 'edit')) = (body IS NOT NULL))
);
CREATE INDEX review_event_thread ON review_event (thread_id);

CREATE TRIGGER review_thread_no_update BEFORE UPDATE ON review_thread
BEGIN SELECT RAISE(ABORT, 'review data is append-only'); END;
CREATE TRIGGER review_thread_no_delete BEFORE DELETE ON review_thread
BEGIN SELECT RAISE(ABORT, 'review data is append-only'); END;
CREATE TRIGGER review_event_no_update BEFORE UPDATE ON review_event
BEGIN SELECT RAISE(ABORT, 'review data is append-only'); END;
CREATE TRIGGER review_event_no_delete BEFORE DELETE ON review_event
BEGIN SELECT RAISE(ABORT, 'review data is append-only'); END;
