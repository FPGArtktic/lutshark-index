-- SPDX-License-Identifier: AGPL-3.0-only
-- SPDX-FileCopyrightText: 2026 Mateusz Okulanis
--
-- Schema version 3: findings.
--
-- A thread can be classified as a finding: Common Criteria components and
-- a verdict. Each classification is an event of action 'classify' whose
-- payload is the JSON in `data`:
--   {"verdict": "pass" | "fail" | "inconclusive" | "n/a" | null,
--    "components": [{"catalogue", "version", "id", "title"}, ...]}
--
-- SQLite cannot change a CHECK constraint, so review_event is rebuilt with
-- the same ids (the documented procedure: the migration runs with foreign
-- keys off and is committed only if foreign_key_check finds nothing).
-- DROP TABLE fires no triggers; the append-only triggers are recreated on
-- the new table.

CREATE TABLE review_event_v3 (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,  -- never reused
    thread_id    INTEGER NOT NULL REFERENCES review_thread (id),
    at           INTEGER NOT NULL,                   -- Unix seconds, UTC
    actor        TEXT,                               -- NULL: anonymous (auth mode none)
    action       TEXT NOT NULL CHECK (action IN
                     ('comment', 'edit', 'delete', 'resolve', 'reopen', 'classify')),
    comment_id   INTEGER REFERENCES review_event (id),
    body         TEXT,
    data         TEXT,                               -- JSON payload of 'classify'
    CHECK ((action IN ('edit', 'delete')) = (comment_id IS NOT NULL)),
    CHECK ((action IN ('comment', 'edit')) = (body IS NOT NULL)),
    CHECK ((action = 'classify') = (data IS NOT NULL))
);
INSERT INTO review_event_v3 (id, thread_id, at, actor, action, comment_id, body)
    SELECT id, thread_id, at, actor, action, comment_id, body
    FROM review_event ORDER BY id;
DROP TABLE review_event;
ALTER TABLE review_event_v3 RENAME TO review_event;
CREATE INDEX review_event_thread ON review_event (thread_id);

CREATE TRIGGER review_event_no_update BEFORE UPDATE ON review_event
BEGIN SELECT RAISE(ABORT, 'review data is append-only'); END;
CREATE TRIGGER review_event_no_delete BEFORE DELETE ON review_event
BEGIN SELECT RAISE(ABORT, 'review data is append-only'); END;
