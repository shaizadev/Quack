//! The session log: an append-only SQLite event log of the tester's edits.
//!
//! # Design
//!
//! * **Rows are addressed by a stable key, never by position.** A row whose
//!   key-column cell is non-empty and unique in the sheet gets `id:<value>`.
//!   The key column is, in order: [`OpenOptions::id_column`] (a project
//!   suite's `id_column`); the column recorded in the store when it was
//!   first keyed, as long as it is still read-only and its values are still
//!   mostly unique (so one blank or duplicated id that flips an inferred
//!   `Id` column to `Info` does not orphan every edit); the schema's `Id`
//!   column. Any
//!   other row gets `h:<hash>#<n>`: a hash of its read-only (`Id` + `Info`)
//!   cells, with `n` the occurrence index among identical rows. Only a sheet
//!   with no read-only column at all falls back to `pos:<row>`. Re-sorting,
//!   inserting or deleting rows therefore keeps every surviving row's edits.
//! * **Columns are addressed by name** (header without its `[hint]`), so
//!   reordering columns is safe. Duplicate names get `#2`, `#3`, ...
//! * **Nothing is applied to the wrong cell.** An event whose row key or
//!   column is no longer present (or whose column stopped accepting that kind
//!   of value) stays in the log and is listed in [`OpenReport::orphaned`]. It
//!   comes back by itself if the row/column reappears.
//! * **One store per worksheet, one writer per store.** See
//!   [`crate::store_path_for`]. The store is opened with an exclusive SQLite
//!   lock held for the life of the [`Session`]; a second opener gets
//!   [`Error::Locked`]. If a store is still incompatible right after the old
//!   one was set aside, the error is [`Error::StoreIncompatible`].
//! * **No silent reset.** A store is set aside (renamed to
//!   `<stem>.stale-<secs>[-n].db`) only when it cannot belong to this sheet:
//!   see [`StaleReason`]. [`Session::open_report`] says what happened.
//!
//! # On-disk layout (schema version 1)
//!
//! `meta(key, value)`: `schema_version`, `source_name` (file name),
//! `source` (full path, informational), `sheet` (JSON `null` or `"name"`),
//! `created_at`, `id_column` (name of the key column last used; absent while
//! no key column was ever used).
//! `events(id, row_key, row_label, col_name, value_json, undone, at)`:
//! `at` is UTC, RFC 3339 with milliseconds (`2026-01-31T09:15:02.123Z`).
//!
//! Version 0 (events keyed by `row`/`col` position) is migrated in place when
//! its fingerprint (headers + row count) still matches the sheet, i.e. in
//! exactly the cases where v0 itself would have resumed; otherwise it is set
//! aside as stale.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, ErrorCode, OptionalExtension, Transaction, TransactionBehavior};

use crate::{ColumnKind, Error, Result, Schema, Sheet, Value};

const SCHEMA_VERSION: u32 = 1;
const NOW_UTC: &str = "strftime('%Y-%m-%dT%H:%M:%fZ','now')";
const SIDECARS: [&str; 3] = ["-journal", "-wal", "-shm"];

const DDL: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE events (
  id INTEGER PRIMARY KEY,
  row_key TEXT NOT NULL,
  row_label TEXT NOT NULL DEFAULT '',
  col_name TEXT NOT NULL,
  value_json TEXT NOT NULL,
  undone INTEGER NOT NULL DEFAULT 0,
  at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
";

/// How the rows of this sheet are identified in the log. When rows use
/// different strategies, the weakest one in use is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RowKeyStrategy {
    /// Every row has a unique, non-empty Id.
    Id,
    /// At least one row is identified by a hash of its read-only cells
    /// (no Id column, or a blank/duplicated Id). Editing such a row's
    /// read-only cells in the source orphans its edits; identical rows are
    /// told apart only by their relative order.
    Content,
    /// The sheet has no read-only column: rows are identified by position,
    /// so re-sorting the source would move edits. Shells should warn.
    Position,
}

/// Why a logged edit could not be attached to the current sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrphanReason {
    /// No row with this key is in the sheet any more.
    RowMissing,
    /// No column with this name is in the sheet any more.
    ColumnMissing,
    /// The column exists but is now read-only or of a kind that cannot hold
    /// the logged value (e.g. a text note for what is now an enum).
    ColumnChanged,
}

/// A live (not undone) edit that is kept in the log but not applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanedEdit {
    /// Stable row key as stored, e.g. `id:TC-7` or `h:9f3c...#0`.
    pub row_key: String,
    /// Human-readable row label recorded with the edit (the Id, else the
    /// first non-empty read-only cell, else `row N`).
    pub row_label: String,
    /// Column name (header without hint).
    pub column: String,
    pub value: Value,
    pub reason: OrphanReason,
}

/// Why an existing store was set aside instead of resumed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaleReason {
    /// The store was written for a file with a different name.
    DifferentSource,
    /// The store was written for another worksheet of the same file.
    DifferentSheet,
    /// The store has a schema version this build does not know (value as stored).
    SchemaVersion(String),
    /// A version-0 store whose sheet has since changed shape; its positional
    /// events cannot be attributed to rows safely.
    LegacyLayout,
    /// Not an SQLite database, corrupt, or not a Quack store.
    Unreadable,
}

impl std::fmt::Display for StaleReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DifferentSource => f.write_str("it belongs to a file with a different name"),
            Self::DifferentSheet => f.write_str("it belongs to another worksheet"),
            Self::SchemaVersion(v) => write!(f, "it has unknown store version {v:?}"),
            Self::LegacyLayout => f.write_str("it is an old-layout store for a sheet that has changed shape"),
            Self::Unreadable => f.write_str("it is not a readable Quack store"),
        }
    }
}

/// Options for [`Session::open_with`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenOptions {
    /// Key rows by this column (header name without hint) whatever its kind,
    /// if the sheet has it. Pass a project suite's `id_column`.
    pub id_column: Option<String>,
}

/// An older store that was renamed out of the way. Nothing is deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleStore {
    /// Where the old store now lives.
    pub path: PathBuf,
    pub reason: StaleReason,
}

/// What [`Session::open`] found and did. Shells should surface `orphaned`
/// and `stale` to the tester.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenReport {
    /// The log is brand new: no store existed, or the old one was set aside.
    pub created: bool,
    /// Number of cells whose logged edit was re-applied.
    pub resumed_edits: usize,
    /// Live edits kept in the log but not applied, one per (row key, column).
    pub orphaned: Vec<OrphanedEdit>,
    /// Set when an incompatible store was renamed away.
    pub stale: Option<StaleStore>,
    /// Set when an older layout was migrated in place (the old version number).
    pub migrated_from: Option<u32>,
    pub row_keys: RowKeyStrategy,
    /// Name of the column rows are keyed by (`id:<value>`), if any. May be a
    /// column the schema now calls `Info`; see the module docs.
    pub id_column: Option<String>,
}

fn fnv(h: &mut u64, bytes: &[u8]) {
    for &x in bytes {
        *h ^= u64::from(x);
        *h = h.wrapping_mul(0x100000001b3);
    }
}
const FNV_SEED: u64 = 0xcbf29ce484222325;

/// The version-0 fingerprint (headers + row count), needed only to decide
/// whether a v0 store can be migrated.
fn fingerprint_v0(sheet: &Sheet) -> String {
    let mut h = FNV_SEED;
    for header in &sheet.headers {
        fnv(&mut h, header.as_bytes());
        fnv(&mut h, &[0]);
    }
    fnv(&mut h, &(sheet.rows.len() as u64).to_le_bytes());
    format!("{h:016x}")
}

fn file_name_lossy(p: &Path) -> String {
    p.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

fn split_items(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in text.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        if !out.iter().any(|o| o == i) {
            out.push(i.to_string());
        }
    }
    out
}

/// The known option `v` names: exact match first, else ignoring ASCII case.
fn canonical<'a>(known: &'a [String], v: &str) -> Option<&'a String> {
    known.iter().find(|k| *k == v).or_else(|| known.iter().find(|k| k.eq_ignore_ascii_case(v)))
}

struct Keys {
    rows: Vec<String>,
    labels: Vec<String>,
    cols: Vec<String>,
    strategy: RowKeyStrategy,
    id_col: Option<usize>,
}

fn column_keys(schema: &Schema) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(schema.columns.len());
    for c in &schema.columns {
        let mut key = c.name.clone();
        let mut n = 2;
        while !seen.insert(key.clone()) {
            key = format!("{}#{n}", c.name);
            n += 1;
        }
        out.push(key);
    }
    out
}

fn column_named(schema: &Schema, name: &str) -> Option<usize> {
    let name = name.trim();
    let exact = schema.columns.iter().find(|c| c.name == name);
    exact.or_else(|| schema.columns.iter().find(|c| c.name.eq_ignore_ascii_case(name))).map(|c| c.index)
}

/// At least half the rows have a value and there are at least 4 distinct
/// values per 5 non-empty ones.
fn mostly_unique(sheet: &Sheet, col: usize) -> bool {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for row in &sheet.rows {
        let v = row[col].trim();
        if !v.is_empty() {
            *count.entry(v).or_default() += 1;
        }
    }
    let nonempty: usize = count.values().sum();
    nonempty > 0 && count.len() * 5 >= nonempty * 4 && nonempty * 2 >= sheet.rows.len()
}

/// Which column rows are keyed by; see the module docs.
fn key_column(sheet: &Sheet, schema: &Schema, forced: Option<&str>, stored: Option<&str>) -> Option<usize> {
    if let Some(c) = forced.and_then(|n| column_named(schema, n)) {
        return Some(c);
    }
    if let Some(c) = stored.and_then(|n| column_named(schema, n))
        && matches!(schema.columns[c].kind, ColumnKind::Id | ColumnKind::Info) && mostly_unique(sheet, c) {
            return Some(c);
        }
    schema.id_column().map(|c| c.index)
}

fn compute_keys(sheet: &Sheet, schema: &Schema, id_col: Option<usize>) -> Keys {
    let cols = column_keys(schema);
    // Read-only columns ordered by key, so column order does not affect the hash.
    let mut read_only: Vec<usize> = schema.columns.iter().filter(|c| !c.editable()).map(|c| c.index).collect();
    let in_sheet_order = read_only.clone();
    read_only.sort_by(|&a, &b| cols[a].cmp(&cols[b]));

    let mut id_count: HashMap<&str, usize> = HashMap::new();
    if let Some(ic) = id_col {
        for row in &sheet.rows {
            *id_count.entry(row[ic].trim()).or_default() += 1;
        }
    }

    let mut occurrences: HashMap<u64, usize> = HashMap::new();
    let mut strategy = RowKeyStrategy::Id;
    let mut rows = Vec::with_capacity(sheet.rows.len());
    let mut labels = Vec::with_capacity(sheet.rows.len());
    for (i, row) in sheet.rows.iter().enumerate() {
        let id = id_col.map_or("", |ic| row[ic].trim());
        labels.push(if !id.is_empty() {
            id.to_string()
        } else {
            in_sheet_order
                .iter()
                .map(|&c| row[c].trim())
                .find(|t| !t.is_empty())
                .map_or_else(|| format!("row {}", i + 1), |t| t.chars().take(80).collect())
        });
        if !id.is_empty() && id_count.get(id) == Some(&1) {
            rows.push(format!("id:{id}"));
        } else if read_only.is_empty() {
            strategy = RowKeyStrategy::Position;
            rows.push(format!("pos:{i}"));
        } else {
            strategy = strategy.max(RowKeyStrategy::Content);
            let mut h = FNV_SEED;
            for &c in &read_only {
                fnv(&mut h, cols[c].as_bytes());
                fnv(&mut h, &[0x1f]);
                fnv(&mut h, row[c].trim().as_bytes());
                fnv(&mut h, &[0x1e]);
            }
            let n = occurrences.entry(h).or_default();
            rows.push(format!("h:{h:016x}#{n}"));
            *n += 1;
        }
    }
    Keys { rows, labels, cols, strategy, id_col }
}

fn validate(sheet: &Sheet, schema: &Schema) -> Result<()> {
    let n = sheet.headers.len();
    if schema.columns.len() != n {
        return Err(Error::SchemaMismatch(format!("schema has {} columns, sheet has {n} headers", schema.columns.len())));
    }
    if let Some((i, c)) = schema.columns.iter().enumerate().find(|(i, c)| c.index != *i) {
        return Err(Error::SchemaMismatch(format!("column {:?} at position {i} has index {}", c.name, c.index)));
    }
    if let Some(r) = sheet.rows.iter().position(|r| r.len() != n) {
        return Err(Error::SchemaMismatch(format!("row {r} has {} cells, expected {n}", sheet.rows[r].len())));
    }
    Ok(())
}

/// Does `value` have the right shape for `kind`? Membership in the option
/// list is checked separately (only for new edits).
fn shape_fits(kind: &ColumnKind, value: &Value) -> bool {
    matches!(
        (kind, value),
        (ColumnKind::Enum { .. } | ColumnKind::Checklist { .. } | ColumnKind::Text, Value::Empty)
            | (ColumnKind::Enum { .. }, Value::Choice(_))
            | (ColumnKind::Checklist { .. }, Value::Checks(_))
            | (ColumnKind::Text, Value::Text(_))
    )
}

enum Prepared {
    Ready { created: bool, migrated_from: Option<u32>, keys: Keys },
    Incompatible(StaleReason),
}

fn table_exists(tx: &Transaction<'_>, name: &str) -> rusqlite::Result<bool> {
    tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)", [name], |r| r.get(0))
}

fn meta_get(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<Option<String>> {
    tx.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0)).optional()
}

/// Rewrite a version-0 store (positional events) into the current layout.
/// Only called when the v0 fingerprint matches, so positions are trustworthy.
fn migrate_v0(tx: &Transaction<'_>, keys: &Keys) -> rusqlite::Result<()> {
    tx.execute_batch("ALTER TABLE events RENAME TO events_v0; DROP TABLE meta;")?;
    tx.execute_batch(DDL)?;
    {
        let mut read = tx.prepare("SELECT id, row, col, value_json, undone, at FROM events_v0 ORDER BY id")?;
        // v0 stored local time; convert with the current zone (best effort).
        let mut write = tx.prepare(&format!(
            "INSERT INTO events(id,row_key,row_label,col_name,value_json,undone,at)
             VALUES (?1,?2,?3,?4,?5,?6,COALESCE(strftime('%Y-%m-%dT%H:%M:%fZ',?7,'utc'),{NOW_UTC}))"
        ))?;
        let mut rows = read.query([])?;
        while let Some(r) = rows.next()? {
            let (id, row, col): (i64, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let (json, undone, at): (String, i64, Option<String>) = (r.get(3)?, r.get(4)?, r.get(5)?);
            let (Some(rk), Some(ck)) = (
                usize::try_from(row).ok().and_then(|i| keys.rows.get(i).map(|k| (i, k))),
                usize::try_from(col).ok().and_then(|i| keys.cols.get(i)),
            ) else {
                continue;
            };
            write.execute(params![id, rk.1, keys.labels[rk.0], ck, json, undone, at])?;
        }
    }
    tx.execute_batch("DROP TABLE events_v0;")
}

/// Take the exclusive lock, check that the store belongs to this sheet,
/// create or migrate the layout. On `Ready` the lock stays held by `conn`.
fn prepare(conn: &mut Connection, sheet: &Sheet, schema: &Schema, opts: &OpenOptions) -> rusqlite::Result<Prepared> {
    conn.busy_timeout(std::time::Duration::ZERO)?;
    // Keep the file lock after the first transaction, for the connection's life.
    conn.query_row("PRAGMA locking_mode=EXCLUSIVE", [], |_| Ok(()))?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Exclusive)?;

    let source_name = file_name_lossy(&sheet.source);
    let sheet_json = serde_json::to_string(&sheet.sheet_name).unwrap_or_else(|_| "null".into());
    let same_name = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();

    let (has_meta, has_events) = (table_exists(&tx, "meta")?, table_exists(&tx, "events")?);
    let version = if has_meta { meta_get(&tx, "schema_version")? } else { None };
    let mut created = false;
    let mut migrated_from = None;
    let stored_id = if has_meta { meta_get(&tx, "id_column")? } else { None };
    let id_col = key_column(sheet, schema, opts.id_column.as_deref(), stored_id.as_deref());
    let keys = compute_keys(sheet, schema, id_col);
    match version {
        Some(v) => {
            if v.parse::<u32>().ok() != Some(SCHEMA_VERSION) || !has_events {
                return Ok(Prepared::Incompatible(StaleReason::SchemaVersion(v)));
            }
            if !meta_get(&tx, "source_name")?.is_some_and(|s| same_name(&s, &source_name)) {
                return Ok(Prepared::Incompatible(StaleReason::DifferentSource));
            }
            if meta_get(&tx, "sheet")?.as_deref() != Some(sheet_json.as_str()) {
                return Ok(Prepared::Incompatible(StaleReason::DifferentSheet));
            }
        }
        None if !has_meta && !has_events => {
            let others: i64 = tx.query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r.get(0))?;
            if others != 0 {
                return Ok(Prepared::Incompatible(StaleReason::Unreadable));
            }
            tx.execute_batch(DDL)?;
            created = true;
        }
        None => {
            let v0_cols: i64 = tx.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('events')
                 WHERE name IN ('id','row','col','value_json','undone','at')",
                [],
                |r| r.get(0),
            )?;
            if !has_meta || v0_cols != 6 {
                return Ok(Prepared::Incompatible(StaleReason::Unreadable));
            }
            let events: i64 = tx.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?;
            if events > 0 {
                if meta_get(&tx, "source")?.is_some_and(|s| !same_name(&file_name_lossy(Path::new(&s)), &source_name)) {
                    return Ok(Prepared::Incompatible(StaleReason::DifferentSource));
                }
                if meta_get(&tx, "fingerprint")? != Some(fingerprint_v0(sheet)) {
                    return Ok(Prepared::Incompatible(StaleReason::LegacyLayout));
                }
            }
            migrate_v0(&tx, &keys)?;
            migrated_from = Some(0);
        }
    }

    let mut put = tx.prepare("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)")?;
    put.execute(["schema_version", &SCHEMA_VERSION.to_string()])?;
    put.execute(["source_name", &source_name])?;
    put.execute(["source", sheet.source.to_string_lossy().as_ref()])?;
    put.execute(["sheet", &sheet_json])?;
    // Never erase a recorded key column: if it comes back, rows key by it again.
    if let Some(c) = id_col {
        put.execute(["id_column", &schema.columns[c].name])?;
    }
    drop(put);
    tx.execute(&format!("INSERT OR IGNORE INTO meta(key,value) VALUES('created_at',{NOW_UTC})"), [])?;
    tx.commit()?;
    Ok(Prepared::Ready { created, migrated_from, keys })
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(suffix);
    s.into()
}

/// Rename the (closed) store and its SQLite sidecars to a unique
/// `<stem>.stale-<secs>[-n].db` next to it. Never overwrites.
///
/// The main file goes first, so a failure leaves the store untouched; if a
/// sidecar then fails to move, everything already moved is moved back, so a
/// database is never separated from its journal and no journal is left
/// beside the fresh store.
fn set_aside(store: &Path) -> std::io::Result<PathBuf> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let stem = store.file_stem().unwrap_or(OsStr::new("quack"));
    let mut n = 0u32;
    let target = loop {
        let mut name = OsString::from(stem);
        name.push(format!(".stale-{secs}"));
        if n > 0 {
            name.push(format!("-{n}"));
        }
        name.push(".db");
        let t = store.with_file_name(name);
        if !t.exists() && SIDECARS.iter().all(|s| !with_suffix(&t, s).exists()) {
            break t;
        }
        n += 1;
    };
    std::fs::rename(store, &target)?;
    let mut moved: Vec<&str> = Vec::new();
    for s in SIDECARS {
        let from = with_suffix(store, s);
        if !from.exists() {
            continue;
        }
        if let Err(e) = std::fs::rename(&from, with_suffix(&target, s)) {
            for m in moved.iter().rev() {
                let _ = std::fs::rename(with_suffix(&target, m), with_suffix(store, m));
            }
            let _ = std::fs::rename(&target, store);
            return Err(e);
        }
        moved.push(s);
    }
    Ok(target)
}

fn is_code(e: &rusqlite::Error, codes: &[ErrorCode]) -> bool {
    e.sqlite_error_code().is_some_and(|c| codes.contains(&c))
}

/// Would a spreadsheet app evaluate this CSV cell? `=`, `@`, tab and CR
/// always; `+`/`-` only before a digit, `(` or `=` (`-2`, `+(1)`, `-=A1`) or
/// a DDE payload (`-cmd|' /C calc'!A0`), so notes like `- step 3 fails` are
/// left alone.
pub(crate) fn formula_like(text: &str) -> bool {
    let mut cs = text.chars();
    match cs.next() {
        Some('=' | '@' | '\t' | '\r') => true,
        Some('+' | '-') => match cs.next() {
            Some(c) if c.is_ascii_digit() || c == '(' || c == '=' => true,
            Some(c) if c.is_alphabetic() => text.contains('|'),
            _ => false,
        },
        _ => false,
    }
}

struct LiveEvent {
    id: i64,
    cell: (usize, usize),
    value: Value,
}

/// A testing session over one sheet. Every edit is appended to an SQLite
/// event log at `store`, so a crashed or closed session resumes where it was.
///
/// The session holds an exclusive lock on the store until it is dropped.
pub struct Session {
    sheet: Sheet,
    schema: Schema,
    store: PathBuf,
    conn: Connection,
    keys: Keys,
    /// Current value per edited cell (row, col).
    edits: HashMap<(usize, usize), Value>,
    /// Applied, not-undone events, oldest first. Authoritative because the
    /// store has a single writer.
    log: Vec<LiveEvent>,
    report: OpenReport,
}

impl Session {
    /// Open (or resume) the session whose log lives at `store` (by
    /// convention [`crate::store_path_for`]) and replay its events onto
    /// `sheet` by row key and column name. See [`Session::open_report`].
    ///
    /// Errors: [`Error::SchemaMismatch`] if `schema` does not describe
    /// `sheet` column for column; [`Error::Locked`] if another session has
    /// the store open; [`Error::StoreIncompatible`] if the store is still
    /// unusable after the old one was set aside.
    pub fn open(sheet: Sheet, schema: Schema, store: &Path) -> Result<Self> {
        Self::open_with(sheet, schema, store, &OpenOptions::default())
    }

    /// [`Session::open`] with options (a project suite's `id_column`).
    pub fn open_with(sheet: Sheet, schema: Schema, store: &Path, opts: &OpenOptions) -> Result<Self> {
        validate(&sheet, &schema)?;
        let locked = || Error::Locked(store.to_path_buf());

        let mut stale = None;
        let (conn, created, migrated_from, keys) = loop {
            let mut conn = Connection::open(store)?;
            let reason = match prepare(&mut conn, &sheet, &schema, opts) {
                Ok(Prepared::Ready { created, migrated_from, keys }) => break (conn, created, migrated_from, keys),
                Ok(Prepared::Incompatible(reason)) => reason,
                Err(e) if is_code(&e, &[ErrorCode::DatabaseBusy, ErrorCode::DatabaseLocked]) => return Err(locked()),
                Err(e) if is_code(&e, &[ErrorCode::NotADatabase, ErrorCode::DatabaseCorrupt]) => StaleReason::Unreadable,
                Err(e) => return Err(e.into()),
            };
            if stale.is_some() {
                // Set aside once already and still incompatible: someone else
                // recreated the store under us, or it cannot be opened at all.
                return Err(Error::StoreIncompatible { path: store.to_path_buf(), reason });
            }
            drop(conn);
            stale = Some(StaleStore { path: set_aside(store)?, reason });
        };

        let row_of: HashMap<&str, usize> = keys.rows.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
        let col_of: HashMap<&str, usize> = keys.cols.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
        let mut edits = HashMap::new();
        let mut log = Vec::new();
        let mut orphaned: Vec<OrphanedEdit> = Vec::new();
        let mut orphan_at: HashMap<(String, String), usize> = HashMap::new();
        {
            let mut st = conn.prepare(
                "SELECT id, row_key, row_label, col_name, value_json FROM events WHERE undone=0 ORDER BY id",
            )?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                let id: i64 = r.get(0)?;
                let (row_key, row_label, column): (String, String, String) = (r.get(1)?, r.get(2)?, r.get(3)?);
                let Ok(value) = serde_json::from_str::<Value>(&r.get::<_, String>(4)?) else { continue };
                let row = row_of.get(row_key.as_str()).copied();
                let col = col_of.get(column.as_str()).copied();
                let reason = match (row, col) {
                    (None, _) => OrphanReason::RowMissing,
                    (_, None) => OrphanReason::ColumnMissing,
                    (Some(_), Some(c)) if !shape_fits(&schema.columns[c].kind, &value) => OrphanReason::ColumnChanged,
                    (Some(row), Some(col)) => {
                        edits.insert((row, col), value.clone());
                        log.push(LiveEvent { id, cell: (row, col), value });
                        continue;
                    }
                };
                let o = OrphanedEdit { row_key: row_key.clone(), row_label, column: column.clone(), value, reason };
                match orphan_at.get(&(row_key.clone(), column.clone())) {
                    Some(&i) => orphaned[i] = o,
                    None => {
                        orphan_at.insert((row_key, column), orphaned.len());
                        orphaned.push(o);
                    }
                }
            }
        }
        let report = OpenReport {
            created,
            resumed_edits: edits.len(),
            orphaned,
            stale,
            migrated_from,
            row_keys: keys.strategy,
            id_column: keys.id_col.map(|c| schema.columns[c].name.clone()),
        };
        Ok(Self { sheet, schema, store: store.to_path_buf(), conn, keys, edits, log, report })
    }

    pub fn sheet(&self) -> &Sheet { &self.sheet }
    pub fn schema(&self) -> &Schema { &self.schema }
    pub fn store_path(&self) -> &Path { &self.store }
    pub fn row_count(&self) -> usize { self.sheet.rows.len() }

    /// What happened when this session was opened: resumed and orphaned
    /// edits, fresh/stale/migrated store, and how rows are identified.
    pub fn open_report(&self) -> &OpenReport { &self.report }

    /// The stable key under which edits of `row` are logged
    /// (`id:<Id>`, `h:<hash>#<n>` or `pos:<row>`).
    pub fn row_key(&self, row: usize) -> Option<&str> {
        self.keys.rows.get(row).map(String::as_str)
    }

    fn check(&self, row: usize, col: usize) -> Result<&str> {
        match self.sheet.rows.get(row).and_then(|r| r.get(col)) {
            Some(s) if col < self.schema.columns.len() => Ok(s),
            _ => Err(Error::OutOfRange { row, col }),
        }
    }

    /// Current value of an editable cell (edits applied over the sheet's own text).
    pub fn value(&self, row: usize, col: usize) -> Result<Value> {
        let orig = self.check(row, col)?;
        if let Some(v) = self.edits.get(&(row, col)) {
            return Ok(v.clone());
        }
        let text = orig.trim();
        Ok(match &self.schema.columns[col].kind {
            _ if text.is_empty() => Value::Empty,
            ColumnKind::Enum { options } => {
                Value::Choice(canonical(options, text).map_or_else(|| text.to_string(), Clone::clone))
            }
            ColumnKind::Checklist { items: known } => {
                let mut items: Vec<String> = Vec::new();
                for i in split_items(text) {
                    let i = canonical(known, &i).cloned().unwrap_or(i);
                    if !items.contains(&i) {
                        items.push(i);
                    }
                }
                if items.is_empty() { Value::Empty } else { Value::Checks(items) }
            }
            ColumnKind::Text | ColumnKind::Id | ColumnKind::Info => Value::Text(orig.to_string()),
        })
    }

    /// Raw current text of any cell: the logical value, without the formula
    /// guard that [`Session::write_back`] may add.
    pub fn cell_text(&self, row: usize, col: usize) -> Result<String> {
        let orig = self.check(row, col)?;
        let Some(v) = self.edits.get(&(row, col)) else { return Ok(orig.to_string()) };
        Ok(match v {
            Value::Empty => String::new(),
            Value::Choice(c) => c.clone(),
            Value::Text(t) => t.clone(),
            Value::Checks(items) => {
                let mut ordered: Vec<&String> = Vec::new();
                if let ColumnKind::Checklist { items: known } = &self.schema.columns[col].kind {
                    ordered.extend(known.iter().filter(|k| items.contains(k)));
                }
                for i in items {
                    if !ordered.contains(&i) {
                        ordered.push(i);
                    }
                }
                ordered.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("; ")
            }
        })
    }

    /// Record an edit. Rejects read-only columns and values not allowed by
    /// the column kind. Choices match options ignoring ASCII case (so a
    /// source value `PASS` fits the option `Pass`) and are stored in the
    /// option's own spelling.
    pub fn set(&mut self, row: usize, col: usize, value: Value) -> Result<()> {
        self.check(row, col)?;
        let column = &self.schema.columns[col];
        if !column.editable() {
            return Err(Error::ReadOnly(col));
        }
        let bad = |why: String| Err(Error::BadValue { col, why });
        let value = match (&column.kind, value) {
            (ColumnKind::Enum { options }, Value::Choice(c)) => match canonical(options, &c) {
                Some(o) => Value::Choice(o.clone()),
                None => return bad(format!("{c:?} is not one of {options:?}")),
            },
            (ColumnKind::Checklist { items }, Value::Checks(cs)) => {
                let mut out: Vec<String> = Vec::with_capacity(cs.len());
                for c in &cs {
                    let Some(i) = canonical(items, c) else { return bad(format!("{c:?} is not one of {items:?}")) };
                    if !out.contains(i) {
                        out.push(i.clone());
                    }
                }
                Value::Checks(out)
            }
            (kind, v) if !shape_fits(kind, &v) => return bad("value type does not match column kind".into()),
            (_, v) => v,
        };
        let json = serde_json::to_string(&value).map_err(|e| Error::BadValue { col, why: e.to_string() })?;
        self.conn.execute(
            "INSERT INTO events(row_key, row_label, col_name, value_json) VALUES (?1, ?2, ?3, ?4)",
            params![self.keys.rows[row], self.keys.labels[row], self.keys.cols[col], json],
        )?;
        let id = self.conn.last_insert_rowid();
        self.edits.insert((row, col), value.clone());
        self.log.push(LiveEvent { id, cell: (row, col), value });
        Ok(())
    }

    /// Undo the most recent edit in the log that is not already undone,
    /// including edits made before this session was opened. Returns the
    /// (row, col) it touched in the *current* sheet order, or None when
    /// there is nothing to undo. Orphaned edits are not visible in this
    /// session and are never undone.
    pub fn undo(&mut self) -> Result<Option<(usize, usize)>> {
        let Some(last) = self.log.last() else { return Ok(None) };
        self.conn.execute("UPDATE events SET undone=1 WHERE id=?1", [last.id])?;
        let cell = last.cell;
        self.log.pop();
        match self.log.iter().rev().find(|e| e.cell == cell) {
            Some(prior) => self.edits.insert(cell, prior.value.clone()),
            None => self.edits.remove(&cell),
        };
        Ok(Some(cell))
    }

    /// Rows the tester has not got to, in order: no result and nothing logged.
    /// Without a result column, rows whose editable cells are all empty.
    pub fn untouched_rows(&self) -> Vec<usize> {
        use crate::results::{result_column, value_status, Status};
        let result = result_column(&self.schema);
        (0..self.sheet.rows.len())
            .filter(|&r| {
                self.schema.columns.iter().filter(|c| c.editable()).all(|c| match self.value(r, c.index) {
                    Ok(v) if result == Some(c.index) => value_status(&v) == Status::Empty,
                    // Cells the sheet came with (a priority, a browser) are not the tester's work.
                    Ok(v) => v == Value::Empty || (result.is_some() && !self.edits.contains_key(&(r, c.index))),
                    Err(_) => false,
                })
            })
            .collect()
    }

    /// Write the sheet with current values as CSV to `out` (header row as in
    /// the source, hints kept). Writes to a temp file, fsyncs it and renames,
    /// so a crash never leaves a half-written file.
    ///
    /// Formula guard: a free-text value the tester typed in this log
    /// (`Value::Text` edit) that starts with `=`, `@`, tab or CR, or with
    /// `+`/`-` followed by a digit, `(` or `=` (or a `-cmd|...` DDE payload), is
    /// written with a leading `'`, so Excel/Sheets show it as text instead of
    /// evaluating it. Cells the tester did not edit are written exactly as
    /// they were in the source, and Enum/Checklist edits are written verbatim
    /// because they can only hold options that already come from the sheet.
    pub fn write_back(&self, out: &Path) -> Result<()> {
        let dir = match out.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let mut name = OsString::from(".");
        name.push(out.file_name().unwrap_or(OsStr::new("out")));
        name.push(format!(".quack-tmp-{}", std::process::id()));
        let tmp = dir.join(name);
        let res = (|| -> Result<()> {
            let file = File::create(&tmp)?;
            let mut w = csv::WriterBuilder::new().flexible(true).from_writer(&file);
            w.write_record(&self.sheet.headers)?;
            for r in 0..self.sheet.rows.len() {
                let mut rec = Vec::with_capacity(self.sheet.headers.len());
                for c in 0..self.sheet.headers.len() {
                    let mut text = self.cell_text(r, c)?;
                    if matches!(self.edits.get(&(r, c)), Some(Value::Text(_))) && formula_like(&text) {
                        text.insert(0, '\'');
                    }
                    rec.push(text);
                }
                w.write_record(&rec)?;
            }
            w.flush()?;
            drop(w);
            file.sync_all()?;
            Ok(())
        })();
        let res = res.and_then(|()| std::fs::rename(&tmp, out).map_err(Error::from));
        if res.is_err() {
            let _ = std::fs::remove_file(&tmp);
            return res;
        }
        // Make the rename itself durable where the platform allows it.
        #[cfg(unix)]
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    }
}
