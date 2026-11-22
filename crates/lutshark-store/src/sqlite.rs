// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! SQLite [`IndexStore`] and [`ReviewStore`] implementation.
//!
//! One database file holds every snapshot. Each symbol, reference and
//! coverage row keeps the columns that queries filter and sort on, and the
//! complete model value as JSON, so a read returns exactly what was stored
//! (see `docs/dev/storage.rst`).
//!
//! # Invariants
//!
//! * The schema is migrated when the store is opened, one transaction per
//!   step, and recorded in `PRAGMA user_version`. A database written by a
//!   newer lutshark (a higher version than [`SCHEMA_VERSION`]) is refused
//!   and never modified.
//! * [`IndexStore::put`] replaces the run of one frontend for one commit in
//!   a single transaction; readers see the old or the new run, never a
//!   mix (write-ahead log).
//! * Results are ordered exactly like [`crate::MemoryStore`]'s: by
//!   frontend name and insertion order, then stably by the documented key.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lutshark_model::{
    CommitId, CoverageEntry, CoverageReport, CoverageStatus, FrontendInfo, FrontendOutput,
    Position, Reference, ReferenceTarget, Symbol, SymbolId,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::review::{self, Action, Anchor, Event, EventId, ReviewStore, Thread, ThreadId};
use crate::{Identifier, IndexStore, StoreError};

/// Schema migrations; entry `i` brings the database from version `i` to
/// version `i + 1`. Entries are never edited once released, only appended.
const MIGRATIONS: &[&str] = &[
    include_str!("sqlite/0001_index.sql"),
    include_str!("sqlite/0002_review.sql"),
    include_str!("sqlite/0003_findings.sql"),
];

/// Schema version this build reads and writes.
pub const SCHEMA_VERSION: u32 = 3;

/// Read-only connections; queries of concurrent requests run in parallel.
const READERS: usize = 4;

/// How long a statement waits for a lock held by another connection.
const BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// An index store in one SQLite database file.
pub struct SqliteStore {
    writer: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    next: AtomicUsize,
}

impl std::fmt::Debug for SqliteStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteStore")
            .field("readers", &self.readers.len())
            .finish_non_exhaustive()
    }
}

fn db(e: &rusqlite::Error) -> StoreError {
    StoreError::Database(e.to_string())
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        db(&e)
    }
}

impl SqliteStore {
    /// Opens (creating if needed) the database at `path` and migrates it to
    /// [`SCHEMA_VERSION`]. A new file is created readable by its owner only.
    ///
    /// # Errors
    ///
    /// [`StoreError::SchemaTooNew`] if the file was written by a newer
    /// lutshark, [`StoreError::Database`] if it cannot be opened, is not a
    /// SQLite database, or a migration fails.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        create_private(path)?;
        let mut writer = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        writer.busy_timeout(BUSY_TIMEOUT)?;
        let mode: String =
            writer.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(StoreError::Database(format!(
                "cannot enable the write-ahead log (journal mode {mode})"
            )));
        }
        writer.pragma_update(None, "synchronous", "NORMAL")?;
        writer.pragma_update(None, "foreign_keys", true)?;
        migrate(&mut writer)?;
        let mut readers = Vec::with_capacity(READERS);
        for _ in 0..READERS {
            let r = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            r.busy_timeout(BUSY_TIMEOUT)?;
            readers.push(Mutex::new(r));
        }
        Ok(Self {
            writer: Mutex::new(writer),
            readers,
            next: AtomicUsize::new(0),
        })
    }

    fn writer(&self) -> Result<MutexGuard<'_, Connection>, StoreError> {
        self.writer.lock().map_err(|_| StoreError::Poisoned)
    }

    fn reader(&self) -> Result<MutexGuard<'_, Connection>, StoreError> {
        let start = self.next.fetch_add(1, Ordering::Relaxed);
        // Prefer an idle connection; otherwise wait for the next in turn.
        for k in 0..self.readers.len() {
            if let Some(m) = self.readers.get((start + k) % self.readers.len())
                && let Ok(guard) = m.try_lock()
            {
                return Ok(guard);
            }
        }
        self.readers
            .get(start % self.readers.len())
            .ok_or(StoreError::Poisoned)?
            .lock()
            .map_err(|_| StoreError::Poisoned)
    }
}

/// Creates `path` with mode 0600 if it does not exist, so that the
/// database (and the `-wal`/`-shm` files SQLite derives from it) are not
/// readable by other users.
fn create_private(path: &Path) -> Result<(), StoreError> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    match opts.open(path) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(StoreError::Database(format!(
            "cannot create {}: {e}",
            path.display()
        ))),
    }
}

fn migrate(conn: &mut Connection) -> Result<(), StoreError> {
    let found: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if found > SCHEMA_VERSION {
        return Err(StoreError::SchemaTooNew {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    // Migrations may rebuild tables, which needs foreign keys off (they
    // cannot be switched inside a transaction); each step is committed only
    // if the foreign keys still hold.
    conn.pragma_update(None, "foreign_keys", false)?;
    let result = (|| {
        for (step, sql) in (found..).zip(MIGRATIONS.iter().skip(found as usize)) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            let broken: Option<String> = tx
                .query_row("PRAGMA foreign_key_check", [], |r| r.get(0))
                .optional()?;
            if let Some(table) = broken {
                return Err(StoreError::Database(format!(
                    "migration {} breaks a foreign key of table {table}",
                    step + 1
                )));
            }
            tx.pragma_update(None, "user_version", step + 1)?;
            tx.commit()?;
        }
        Ok(())
    })();
    conn.pragma_update(None, "foreign_keys", true)?;
    result
}

impl SqliteStore {
    /// The schema version of the open database.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] if the query fails.
    pub fn schema_version(&self) -> Result<u32, StoreError> {
        Ok(self
            .reader()?
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }
}

/// The lowercase string of an enumeration's JSON form, or its JSON text
/// for values that are not plain strings.
fn enum_str<T: Serialize>(v: &T) -> Result<String, StoreError> {
    let value = serde_json::to_value(v).map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(match value {
        serde_json::Value::String(s) => s,
        other => other.to_string(),
    })
}

fn to_json<T: Serialize>(v: &T) -> Result<String, StoreError> {
    serde_json::to_string(v).map_err(|e| StoreError::Database(e.to_string()))
}

/// Rows whose `json` leaves out what the row's columns and its run hold.
#[derive(Clone, Copy)]
enum Table {
    /// `symbol`: `id`, `name`, `kind`, `language` are columns.
    Symbol,
    /// `reference`: `kind`, `confidence`, `target` are columns.
    Reference,
}

impl Table {
    /// Keys of the model value that are not stored in `json`.
    fn columns_keys(self) -> &'static [&'static str] {
        match self {
            Self::Symbol => &["id", "name", "kind", "language", "location", "provenance"],
            Self::Reference => &["kind", "confidence", "target", "location", "provenance"],
        }
    }

    /// The columns [`rows`] reads, for table alias `x` and run alias `r`.
    fn columns(self, x: &str) -> String {
        let own = match self {
            Self::Symbol => format!("{x}.symbol_id, {x}.name, {x}.kind, {x}.language"),
            Self::Reference => {
                format!("{x}.kind, {x}.confidence, {x}.target_id, {x}.target_name")
            }
        };
        format!(
            "{x}.json, {x}.path, {x}.line, {x}.col, {x}.end_line, {x}.end_col, \
             r.frontend, r.version, r.commit_id, {own}"
        )
    }
}

/// The JSON stored for a symbol or reference: the model value without the
/// keys its columns and its run already hold.
fn compact_json<T: Serialize>(v: &T, table: Table) -> Result<String, StoreError> {
    let mut value = serde_json::to_value(v).map_err(|e| StoreError::Database(e.to_string()))?;
    if let serde_json::Value::Object(m) = &mut value {
        for k in table.columns_keys() {
            m.remove(*k);
        }
    }
    Ok(value.to_string())
}

/// An enumeration stored by [`enum_str`], back as a JSON value.
fn enum_value(s: String) -> serde_json::Value {
    if s.starts_with('{') || s.starts_with('[') {
        serde_json::from_str(&s).unwrap_or(serde_json::Value::String(s))
    } else {
        serde_json::Value::String(s)
    }
}

/// One row as read by [`rows`].
type Row = (
    String,
    String,
    u32,
    u32,
    Option<u32>,
    Option<u32>,
    String,
    String,
    String,
    [Option<String>; 4],
);

/// Runs `sql` (which must select [`Table::columns`]) and rebuilds each
/// value from its JSON, its columns and its run.
fn rows<T: DeserializeOwned>(
    conn: &Connection,
    table: Table,
    sql: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<T>, StoreError> {
    use serde_json::{Value, json};
    let mut stmt = conn.prepare_cached(sql)?;
    let found = stmt.query_map(args, |r| -> rusqlite::Result<Row> {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
            r.get(8)?,
            [r.get(9)?, r.get(10)?, r.get(11)?, r.get(12)?],
        ))
    })?;
    let mut out = Vec::new();
    for row in found {
        let (json, path, line, col, end_line, end_col, frontend, version, commit, own) = row?;
        let mut value: Value = from_json(&json)?;
        let Value::Object(m) = &mut value else {
            return Err(StoreError::Database("stored value is not an object".into()));
        };
        let mut location = json!({ "path": path, "start": { "line": line, "column": col } });
        if let (Some(el), Some(ec), Value::Object(loc)) = (end_line, end_col, &mut location) {
            loc.insert("end".into(), json!({ "line": el, "column": ec }));
        }
        m.insert("location".into(), location);
        m.insert(
            "provenance".into(),
            json!({ "frontend": frontend, "frontend_version": version, "commit": commit }),
        );
        let [first, second, third, fourth] = own;
        match table {
            Table::Symbol => {
                m.insert("id".into(), json!(first));
                m.insert("name".into(), json!(second));
                m.insert("kind".into(), enum_column(third));
                m.insert("language".into(), enum_column(fourth));
            }
            Table::Reference => {
                m.insert("kind".into(), enum_column(first));
                m.insert("confidence".into(), enum_column(second));
                let target = match (third, fourth) {
                    (Some(id), _) => json!({ "type": "symbol", "id": id }),
                    (None, name) => json!({ "type": "unresolved", "name": name }),
                };
                m.insert("target".into(), target);
            }
        }
        out.push(
            serde_json::from_value(value)
                .map_err(|e| StoreError::Database(format!("stored value: {e}")))?,
        );
    }
    Ok(out)
}

/// A nullable enumeration column as a JSON value.
fn enum_column(s: Option<String>) -> serde_json::Value {
    s.map_or(serde_json::Value::Null, enum_value)
}

fn from_json<T: DeserializeOwned>(s: &str) -> Result<T, StoreError> {
    serde_json::from_str(s).map_err(|e| StoreError::Database(format!("stored value: {e}")))
}

/// Key under which identifiers are matched (see [`IndexStore::identifier`]).
fn name_key(name: &str) -> String {
    name.trim_start_matches('\\').to_ascii_lowercase()
}

fn require(conn: &Connection, commit: &CommitId) -> Result<(), StoreError> {
    let found = conn
        .query_row(
            "SELECT 1 FROM snapshot WHERE commit_id = ?1",
            [commit.as_str()],
            |_| Ok(()),
        )
        .optional()?;
    found.ok_or_else(|| StoreError::UnknownCommit(commit.clone()))
}

/// Runs `sql` with `args` and decodes the single JSON column of each row.
fn json_rows<T: DeserializeOwned>(
    conn: &Connection,
    sql: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<T>, StoreError> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(args, |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(from_json(&row?)?);
    }
    Ok(out)
}

fn by_location(mut refs: Vec<Reference>) -> Vec<Reference> {
    refs.sort_by(|a, b| a.location.cmp(&b.location));
    refs
}

fn insert_run(tx: &Transaction<'_>, output: &FrontendOutput) -> Result<(), StoreError> {
    let commit = output.commit.as_str();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    tx.execute(
        "INSERT OR IGNORE INTO snapshot (commit_id, indexed_at) VALUES (?1, ?2)",
        params![commit, now],
    )?;
    tx.execute(
        "DELETE FROM frontend_run WHERE commit_id = ?1 AND frontend = ?2",
        params![commit, output.frontend.name],
    )?;
    tx.execute(
        "INSERT INTO frontend_run (commit_id, frontend, version) VALUES (?1, ?2, ?3)",
        params![commit, output.frontend.name, output.frontend.version],
    )?;
    let run = tx.last_insert_rowid();

    let mut file = tx.prepare_cached(
        "INSERT INTO file (run_id, path, language, status, reason, json) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    for e in &output.coverage.entries {
        let (status, reason) = match &e.status {
            CoverageStatus::Indexed => ("indexed", None),
            CoverageStatus::Partial { reason } => ("partial", Some(reason)),
            CoverageStatus::Skipped { reason } => ("skipped", Some(reason)),
            CoverageStatus::Failed { reason } => ("failed", Some(reason)),
        };
        let language = e.language.as_ref().map(enum_str).transpose()?;
        file.execute(params![
            run,
            e.path.as_str(),
            language,
            status,
            reason,
            to_json(e)?
        ])?;
    }

    let mut sym = tx.prepare_cached(
        "INSERT INTO symbol (run_id, symbol_id, name, name_lower, name_key, kind, language, \
         path, line, col, end_line, end_col, json) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?;
    for s in &output.symbols {
        sym.execute(params![
            run,
            s.id.as_str(),
            s.name,
            s.name.to_lowercase(),
            name_key(&s.name),
            enum_str(&s.kind)?,
            enum_str(&s.language)?,
            s.location.path.as_str(),
            s.location.start.line(),
            s.location.start.column(),
            s.location.end.map(Position::line),
            s.location.end.map(Position::column),
            compact_json(s, Table::Symbol)?
        ])?;
    }

    let mut rf = tx.prepare_cached(
        "INSERT INTO reference (run_id, kind, path, line, col, end_line, end_col, target_id, \
         target_name, target_key, confidence, json) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for r in &output.references {
        let (target_id, target_name, target_key) = match &r.target {
            ReferenceTarget::Symbol { id } => (Some(id.as_str()), None, None),
            ReferenceTarget::Unresolved { name } => {
                (None, Some(name.as_str()), Some(name_key(name)))
            }
        };
        rf.execute(params![
            run,
            enum_str(&r.kind)?,
            r.location.path.as_str(),
            r.location.start.line(),
            r.location.start.column(),
            r.location.end.map(Position::line),
            r.location.end.map(Position::column),
            target_id,
            target_name,
            target_key,
            enum_str(&r.confidence)?,
            compact_json(r, Table::Reference)?
        ])?;
    }
    Ok(())
}

impl IndexStore for SqliteStore {
    fn put(&self, output: FrontendOutput) -> Result<(), StoreError> {
        let issues = output.check_consistency();
        if !issues.is_empty() {
            return Err(StoreError::Inconsistent(issues));
        }
        let mut conn = self.writer()?;
        let tx = conn.transaction()?;
        insert_run(&tx, &output)?;
        tx.commit()?;
        Ok(())
    }

    fn commits(&self) -> Result<Vec<CommitId>, StoreError> {
        let conn = self.reader()?;
        let mut stmt = conn.prepare_cached("SELECT commit_id FROM snapshot ORDER BY seq")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(CommitId::new(row?).map_err(|e| StoreError::Database(e.to_string()))?);
        }
        Ok(out)
    }

    fn frontends(&self, commit: &CommitId) -> Result<Vec<FrontendInfo>, StoreError> {
        let conn = self.reader()?;
        require(&conn, commit)?;
        let mut stmt = conn.prepare_cached(
            "SELECT frontend, version FROM frontend_run WHERE commit_id = ?1 ORDER BY frontend",
        )?;
        let rows = stmt.query_map([commit.as_str()], |r| {
            Ok(FrontendInfo {
                name: r.get(0)?,
                version: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn forget(&self, commit: &CommitId) -> Result<(), StoreError> {
        let conn = self.writer()?;
        conn.execute(
            "DELETE FROM snapshot WHERE commit_id = ?1",
            [commit.as_str()],
        )?;
        Ok(())
    }

    fn search_symbols(
        &self,
        commit: &CommitId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Symbol>, StoreError> {
        let conn = self.reader()?;
        require(&conn, commit)?;
        rows(
            &conn,
            Table::Symbol,
            &format!(
                "SELECT {} FROM symbol s JOIN frontend_run r ON r.id = s.run_id \
             WHERE r.commit_id = ?1 AND instr(s.name_lower, ?2) > 0 \
             ORDER BY s.name, s.symbol_id, r.frontend, s.id LIMIT ?3",
                Table::Symbol.columns("s")
            ),
            params![
                commit.as_str(),
                query.to_lowercase(),
                i64::try_from(limit).unwrap_or(i64::MAX)
            ],
        )
    }

    fn symbol(&self, commit: &CommitId, id: &SymbolId) -> Result<Option<Symbol>, StoreError> {
        let conn = self.reader()?;
        require(&conn, commit)?;
        let found: Vec<Symbol> = rows(
            &conn,
            Table::Symbol,
            &format!(
                "SELECT {} FROM symbol s JOIN frontend_run r ON r.id = s.run_id \
             WHERE r.commit_id = ?1 AND s.symbol_id = ?2 ORDER BY r.frontend, s.id LIMIT 1",
                Table::Symbol.columns("s")
            ),
            params![commit.as_str(), id.as_str()],
        )?;
        Ok(found.into_iter().next())
    }

    fn references_to(
        &self,
        commit: &CommitId,
        id: &SymbolId,
    ) -> Result<Vec<Reference>, StoreError> {
        let conn = self.reader()?;
        require(&conn, commit)?;
        Ok(by_location(rows(
            &conn,
            Table::Reference,
            &format!(
                "SELECT {} FROM reference f JOIN frontend_run r ON r.id = f.run_id \
             WHERE r.commit_id = ?1 AND f.target_id = ?2 ORDER BY r.frontend, f.id",
                Table::Reference.columns("f")
            ),
            params![commit.as_str(), id.as_str()],
        )?))
    }

    fn identifier(&self, commit: &CommitId, name: &str) -> Result<Identifier, StoreError> {
        let conn = self.reader()?;
        require(&conn, commit)?;
        let key = name_key(name);
        let mut definitions: Vec<Symbol> = rows(
            &conn,
            Table::Symbol,
            &format!(
                "SELECT {} FROM symbol s JOIN frontend_run r ON r.id = s.run_id \
             WHERE r.commit_id = ?1 AND s.name_key = ?2 ORDER BY r.frontend, s.id",
                Table::Symbol.columns("s")
            ),
            params![commit.as_str(), key],
        )?;
        definitions.sort_by(|a, b| a.location.cmp(&b.location));
        let references = by_location(rows(
            &conn,
            Table::Reference,
            &format!(
                "SELECT {} FROM reference f JOIN frontend_run r ON r.id = f.run_id \
             WHERE r.commit_id = ?1 AND (f.target_key = ?2 OR f.target_id IN \
               (SELECT s.symbol_id FROM symbol s JOIN frontend_run r2 ON r2.id = s.run_id \
                WHERE r2.commit_id = ?1 AND s.name_key = ?2)) \
             ORDER BY r.frontend, f.id",
                Table::Reference.columns("f")
            ),
            params![commit.as_str(), key],
        )?);
        Ok(Identifier {
            definitions,
            references,
        })
    }

    fn unresolved(&self, commit: &CommitId) -> Result<Vec<Reference>, StoreError> {
        let conn = self.reader()?;
        require(&conn, commit)?;
        Ok(by_location(rows(
            &conn,
            Table::Reference,
            &format!(
                "SELECT {} FROM reference f JOIN frontend_run r ON r.id = f.run_id \
             WHERE r.commit_id = ?1 AND f.target_id IS NULL ORDER BY r.frontend, f.id",
                Table::Reference.columns("f")
            ),
            [commit.as_str()],
        )?))
    }

    fn coverage(&self, commit: &CommitId) -> Result<CoverageReport, StoreError> {
        let conn = self.reader()?;
        require(&conn, commit)?;
        let entries: Vec<CoverageEntry> = json_rows(
            &conn,
            "SELECT f.json FROM file f JOIN frontend_run r ON r.id = f.run_id \
             WHERE r.commit_id = ?1 ORDER BY r.frontend, f.id",
            [commit.as_str()],
        )?;
        let mut report = CoverageReport::new();
        report.entries = entries;
        Ok(report)
    }
}

/// Reads the threads selected by `filter` (a condition on `review_thread`
/// aliased `t`, with `args`), with their events, in id order.
fn load_threads(
    conn: &Connection,
    filter: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<Vec<Thread>, StoreError> {
    let bad = |e: lutshark_model::ModelError| StoreError::Database(e.to_string());
    let mut threads = Vec::new();
    {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT t.id, t.project, t.commit_id, t.path, t.line_start, t.line_end, t.excerpt \
             FROM review_thread t WHERE {filter} ORDER BY t.id"
        ))?;
        let mut rows = stmt.query(args)?;
        while let Some(r) = rows.next()? {
            threads.push(Thread {
                id: ThreadId(r.get(0)?),
                anchor: Anchor {
                    project: r.get(1)?,
                    commit: CommitId::new(r.get::<_, String>(2)?).map_err(bad)?,
                    path: lutshark_model::RepoPath::new(r.get::<_, String>(3)?).map_err(bad)?,
                    start: r.get(4)?,
                    end: r.get(5)?,
                    excerpt: r.get(6)?,
                },
                events: Vec::new(),
            });
        }
    }
    let mut stmt = conn.prepare_cached(
        "SELECT id, at, actor, action, comment_id, body, data FROM review_event \
         WHERE thread_id = ?1 ORDER BY id",
    )?;
    for t in &mut threads {
        let mut rows = stmt.query([t.id.0])?;
        while let Some(r) = rows.next()? {
            let name: String = r.get(3)?;
            let comment = r.get::<_, Option<i64>>(4)?.map(EventId);
            let body: Option<String> = r.get(5)?;
            let data: Option<String> = r.get(6)?;
            let action = match (name.as_str(), comment, body, data) {
                ("comment", None, Some(body), None) => Action::Comment { body },
                ("edit", Some(comment), Some(body), None) => Action::Edit { comment, body },
                ("delete", Some(comment), None, None) => Action::Delete { comment },
                ("resolve", None, None, None) => Action::Resolve,
                ("reopen", None, None, None) => Action::Reopen,
                ("classify", None, None, Some(data)) => {
                    let c: Classification = from_json(&data)?;
                    Action::Classify {
                        verdict: c.verdict,
                        components: c.components,
                        rationale: c.rationale,
                    }
                }
                _ => {
                    return Err(StoreError::Database(format!(
                        "malformed review event {}",
                        r.get::<_, i64>(0)?
                    )));
                }
            };
            t.events.push(Event {
                id: EventId(r.get(0)?),
                at: r.get(1)?,
                actor: r.get(2)?,
                action,
            });
        }
    }
    Ok(threads)
}

/// The payload of a `classify` event, as stored in `data`.
#[derive(serde::Serialize, serde::Deserialize)]
struct Classification {
    verdict: Option<review::Verdict>,
    components: Vec<review::ComponentRef>,
    /// Absent in events written before rationales existed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    rationale: String,
}

fn insert_event(
    tx: &Transaction<'_>,
    thread: ThreadId,
    action: &Action,
    actor: Option<&str>,
    at: i64,
) -> Result<EventId, StoreError> {
    let (comment, body, data) = match action {
        Action::Comment { body } => (None, Some(body.as_str()), None),
        Action::Edit { comment, body } => (Some(comment.0), Some(body.as_str()), None),
        Action::Delete { comment } => (Some(comment.0), None, None),
        Action::Resolve | Action::Reopen => (None, None, None),
        Action::Classify {
            verdict,
            components,
            rationale,
        } => (
            None,
            None,
            Some(to_json(&Classification {
                verdict: *verdict,
                components: components.clone(),
                rationale: rationale.clone(),
            })?),
        ),
    };
    tx.execute(
        "INSERT INTO review_event (thread_id, at, actor, action, comment_id, body, data) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![thread.0, at, actor, action.name(), comment, body, data],
    )?;
    Ok(EventId(tx.last_insert_rowid()))
}

impl ReviewStore for SqliteStore {
    fn open_thread(
        &self,
        anchor: &Anchor,
        body: &str,
        actor: Option<&str>,
        at: i64,
    ) -> Result<ThreadId, StoreError> {
        review::check_anchor(anchor)?;
        let action = Action::Comment {
            body: body.to_owned(),
        };
        let empty = Thread {
            id: ThreadId(0),
            anchor: anchor.clone(),
            events: Vec::new(),
        };
        review::check_action(&empty, &action)?;
        let mut conn = self.writer()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO review_thread (project, commit_id, path, line_start, line_end, excerpt) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                anchor.project,
                anchor.commit.as_str(),
                anchor.path.as_str(),
                anchor.start,
                anchor.end,
                anchor.excerpt
            ],
        )?;
        let id = ThreadId(tx.last_insert_rowid());
        insert_event(&tx, id, &action, actor, at)?;
        tx.commit()?;
        Ok(id)
    }

    fn append(
        &self,
        thread: ThreadId,
        action: &Action,
        actor: Option<&str>,
        at: i64,
    ) -> Result<EventId, StoreError> {
        let mut conn = self.writer()?;
        // The check and the insert run under the one writer connection, so
        // no other action can come between them.
        let tx = conn.transaction()?;
        let current = load_threads(&tx, "t.id = ?1", &[&thread.0])?
            .pop()
            .ok_or(StoreError::NoSuchThread(thread))?;
        review::check_action(&current, action)?;
        let id = insert_event(&tx, thread, action, actor, at)?;
        tx.commit()?;
        Ok(id)
    }

    fn thread(&self, id: ThreadId) -> Result<Option<Thread>, StoreError> {
        let conn = self.reader()?;
        Ok(load_threads(&conn, "t.id = ?1", &[&id.0])?.pop())
    }

    fn threads(
        &self,
        project: &str,
        path: Option<&lutshark_model::RepoPath>,
    ) -> Result<Vec<Thread>, StoreError> {
        let conn = self.reader()?;
        match path {
            Some(p) => load_threads(
                &conn,
                "t.project = ?1 AND t.path = ?2",
                &[&project, &p.as_str()],
            ),
            None => load_threads(&conn, "t.project = ?1", &[&project]),
        }
    }
}
