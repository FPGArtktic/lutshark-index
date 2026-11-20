-- SPDX-License-Identifier: AGPL-3.0-only
-- SPDX-FileCopyrightText: 2026 Mateusz Okulanis
--
-- Schema version 1: the index, one snapshot per git commit.
--
-- Every symbol, reference and coverage row keeps the queryable columns
-- and, in `json`, the model value as serialised by serde. For symbols and
-- references `json` holds only what no column holds (for example detail
-- and parent): identifiers, names, enumerations, the target and the
-- location are columns, the provenance is the row's frontend_run, and
-- all of them are put back on read, so that a read returns exactly what
-- was stored. Enumerations are the
-- lowercase strings of the JSON form. The CHECK constraints repeat the
-- invariants of FrontendOutput::check_consistency.

CREATE TABLE snapshot (
    seq          INTEGER PRIMARY KEY AUTOINCREMENT,  -- order of first storage
    commit_id    TEXT NOT NULL UNIQUE,               -- 40 or 64 lowercase hex
    indexed_at   INTEGER NOT NULL                    -- Unix seconds, UTC
);

CREATE TABLE frontend_run (
    id           INTEGER PRIMARY KEY,
    commit_id    TEXT NOT NULL REFERENCES snapshot (commit_id) ON DELETE CASCADE,
    frontend     TEXT NOT NULL,
    version      TEXT NOT NULL,
    UNIQUE (commit_id, frontend)
);

CREATE TABLE file (
    id           INTEGER PRIMARY KEY,
    run_id       INTEGER NOT NULL REFERENCES frontend_run (id) ON DELETE CASCADE,
    path         TEXT NOT NULL,
    language     TEXT,
    status       TEXT NOT NULL CHECK (status IN
                     ('indexed', 'partial', 'skipped', 'failed')),
    reason       TEXT,
    json         TEXT NOT NULL,
    CHECK ((status = 'indexed') = (reason IS NULL)),
    UNIQUE (run_id, path)
);

CREATE TABLE symbol (
    id           INTEGER PRIMARY KEY,
    run_id       INTEGER NOT NULL REFERENCES frontend_run (id) ON DELETE CASCADE,
    symbol_id    TEXT NOT NULL,
    name         TEXT NOT NULL,
    name_lower   TEXT NOT NULL,     -- Unicode lower case, for substring search
    name_key     TEXT NOT NULL,     -- identifier key: no leading '\', ASCII lower case
    kind         TEXT NOT NULL,
    language     TEXT NOT NULL,
    path         TEXT NOT NULL,
    line         INTEGER NOT NULL CHECK (line >= 1),
    col          INTEGER NOT NULL CHECK (col >= 1),
    end_line     INTEGER CHECK (end_line >= 1),
    end_col      INTEGER CHECK (end_col >= 1),
    json         TEXT NOT NULL,
    CHECK ((end_line IS NULL) = (end_col IS NULL)),
    UNIQUE (run_id, symbol_id)
);
CREATE INDEX symbol_key ON symbol (name_key);
CREATE INDEX symbol_sid ON symbol (symbol_id);

CREATE TABLE reference (
    id           INTEGER PRIMARY KEY,
    run_id       INTEGER NOT NULL REFERENCES frontend_run (id) ON DELETE CASCADE,
    kind         TEXT NOT NULL,
    path         TEXT NOT NULL,
    line         INTEGER NOT NULL CHECK (line >= 1),
    col          INTEGER NOT NULL CHECK (col >= 1),
    end_line     INTEGER CHECK (end_line >= 1),
    end_col      INTEGER CHECK (end_col >= 1),
    target_id    TEXT,              -- NULL if unresolved
    target_name  TEXT,              -- set if unresolved
    target_key   TEXT,              -- identifier key of target_name
    confidence   TEXT NOT NULL CHECK (confidence IN
                     ('exact', 'resolved', 'heuristic', 'unresolved')),
    json         TEXT NOT NULL,
    CHECK ((end_line IS NULL) = (end_col IS NULL)),
    CHECK ((target_id IS NULL) = (confidence = 'unresolved')),
    CHECK ((target_id IS NULL) = (target_name IS NOT NULL))
);
CREATE INDEX reference_run ON reference (run_id);
CREATE INDEX reference_target ON reference (target_id);
CREATE INDEX reference_key ON reference (target_key);
