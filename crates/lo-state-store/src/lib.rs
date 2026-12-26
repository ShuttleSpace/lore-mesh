//! SQLite control-state store: schema v4, migrations/backup, append-only
//! events, durable task state and operation_id + request_hash idempotency.
//! Lore owns VCS data.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};

pub const SCHEMA_VERSION: i64 = 4;
pub const SCHEMA_V1_SQL: &str = include_str!("../schema/v1.sql");
pub const SCHEMA_V2_SQL: &str = include_str!("../schema/v2.sql");
pub const SCHEMA_V3_SQL: &str = include_str!("../schema/v3.sql");
pub const SCHEMA_V4_SQL: &str = include_str!("../schema/v4.sql");

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    Integrity(String),
    Json(String),
    LockBusy(String),
    RevisionConflict { expected: u64, actual: u64 },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Sqlite(e) => write!(f, "sqlite: {e}"),
            StoreError::Io(e) => write!(f, "io: {e}"),
            StoreError::Integrity(m) => write!(f, "integrity: {m}"),
            StoreError::Json(m) => write!(f, "json: {m}"),
            StoreError::LockBusy(m) => write!(f, "lock busy: {m}"),
            StoreError::RevisionConflict { expected, actual } => write!(
                f,
                "control-state revision conflict: expected {expected}, actual {actual}"
            ),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(value: rusqlite::Error) -> Self {
        StoreError::Sqlite(value)
    }
}

impl From<std::io::Error> for StoreError {
    fn from(value: std::io::Error) -> Self {
        StoreError::Io(value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub from_version: i64,
    pub to_version: i64,
    pub backup_path: Option<String>,
    pub integrity_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BeginOutcome {
    Started,
    Existing {
        status: String,
        result_json: Option<String>,
    },
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRecord {
    pub sequence: i64,
    pub event_id: String,
    pub kind: String,
    pub operation_id: Option<String>,
    pub payload: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRecord {
    pub task_id: String,
    pub state: String,
    pub result_json: Option<String>,
    pub correlation_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggregateRecord {
    pub kind: String,
    pub aggregate_id: String,
    pub version: u64,
    pub state_json: String,
    pub updated_at: String,
}

/// One partitioned control-state write applied atomically with the control revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AggregateWrite {
    Upsert {
        kind: String,
        aggregate_id: String,
        state_json: String,
    },
    Delete {
        kind: String,
        aggregate_id: String,
    },
}

pub struct Store {
    conn: Connection,
}

pub fn hash_request(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn now() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".to_string())
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        Ok(Self { conn })
    }

    pub fn from_connection(conn: Connection) -> Self {
        Self { conn }
    }

    pub fn schema_version(&self) -> Result<i64, StoreError> {
        let v: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        Ok(v)
    }

    pub fn integrity_check(&self) -> Result<bool, StoreError> {
        let result: String = self
            .conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        Ok(result == "ok")
    }

    fn has_user_tables(&self) -> Result<bool, StoreError> {
        let count: i64 = self.conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            [],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    pub fn migrate(&mut self) -> Result<MigrationReport, StoreError> {
        self.migrate_with_backup(None)
    }

    /// Backup (when requested and a database already has content), then apply
    /// the migration in one transaction, verify integrity and recover forward.
    pub fn migrate_with_backup(
        &mut self,
        backup_path: Option<&Path>,
    ) -> Result<MigrationReport, StoreError> {
        let from_version = self.schema_version()?;
        if from_version > SCHEMA_VERSION {
            return Err(StoreError::Integrity(format!(
                "database schema version {from_version} is newer than supported {SCHEMA_VERSION}"
            )));
        }
        if from_version == SCHEMA_VERSION {
            let integrity_ok = self.integrity_check()?;
            if !integrity_ok {
                return Err(StoreError::Integrity("integrity_check failed".into()));
            }
            return Ok(MigrationReport {
                from_version,
                to_version: SCHEMA_VERSION,
                backup_path: backup_path.map(|p| p.display().to_string()),
                integrity_ok,
            });
        }
        let mut backup_used = None;
        if let Some(path) = backup_path {
            if self.has_user_tables()? || from_version > 0 {
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                if path.exists() {
                    fs::remove_file(path)?;
                }
                let path_str = path.to_string_lossy().to_string();
                self.conn.execute("VACUUM INTO ?1", params![path_str])?;
                backup_used = Some(path.to_string_lossy().to_string());
            }
        }
        if from_version < 1 {
            self.apply_v1_transaction()?;
        }
        if from_version < 2 {
            self.apply_v2_transaction()?;
        }
        if from_version < 3 {
            self.apply_v3_transaction()?;
        }
        if from_version < 4 {
            self.apply_v4_transaction()?;
        }
        let integrity_ok = self.integrity_check()?;
        if !integrity_ok {
            return Err(StoreError::Integrity(
                "post-migration integrity_check failed".into(),
            ));
        }
        Ok(MigrationReport {
            from_version,
            to_version: SCHEMA_VERSION,
            backup_path: backup_used,
            integrity_ok,
        })
    }

    fn apply_v1_transaction(&mut self) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(SCHEMA_V1_SQL)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_migrations(version, applied_at, description) VALUES (1, ?1, ?2)",
            params![now(), "phase0 schema v1"],
        )?;
        tx.execute_batch("PRAGMA user_version = 1;")?;
        tx.commit()?;
        Ok(())
    }

    fn apply_v2_transaction(&mut self) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(SCHEMA_V2_SQL)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_migrations(version, applied_at, description) VALUES (2, ?1, ?2)",
            params![now(), "durable tasks schema v2"],
        )?;
        tx.execute_batch("PRAGMA user_version = 2;")?;
        tx.commit()?;
        Ok(())
    }

    fn apply_v3_transaction(&mut self) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(SCHEMA_V3_SQL)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_migrations(version, applied_at, description) VALUES (3, ?1, ?2)",
            params![now(), "server control-state schema v3"],
        )?;
        tx.execute_batch("PRAGMA user_version = 3;")?;
        tx.commit()?;
        Ok(())
    }

    fn apply_v4_transaction(&mut self) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(SCHEMA_V4_SQL)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_migrations(version, applied_at, description) VALUES (4, ?1, ?2)",
            params![now(), "durable domain aggregates schema v4"],
        )?;
        tx.execute_batch("PRAGMA user_version = 4;")?;
        tx.commit()?;
        Ok(())
    }

    /// Test hook: exercise rollback on a failing migration statement.
    #[doc(hidden)]
    pub fn apply_bad_migration_for_test(&mut self, bad_sql: &str) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(SCHEMA_V1_SQL)?;
        tx.execute_batch(SCHEMA_V2_SQL)?;
        tx.execute_batch(bad_sql)?;
        tx.execute_batch("PRAGMA user_version = 2;")?;
        tx.commit()?;
        Ok(())
    }

    pub fn restore_from_backup(&mut self, backup_path: &Path) -> Result<(), StoreError> {
        // Validate the backup first, then replace the live database file.
        let backup = Connection::open(backup_path)?;
        let ok: String = backup.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        if ok != "ok" {
            return Err(StoreError::Integrity(
                "backup integrity_check failed".into(),
            ));
        }
        drop(backup);
        let live_path: Option<String> = self
            .conn
            .query_row(
                "SELECT file FROM pragma_database_list WHERE name='main'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let Some(live) = live_path else {
            return Err(StoreError::Integrity(
                "only file-backed stores can be restored".into(),
            ));
        };
        if live.is_empty() || live == ":memory:" {
            return Err(StoreError::Integrity(
                "only file-backed stores can be restored".into(),
            ));
        }
        let old = std::mem::replace(&mut self.conn, Connection::open_in_memory()?);
        drop(old);
        atomic_copy_replace(backup_path, Path::new(&live))?;
        let conn = Connection::open(&live)?;
        self.conn = conn;
        Ok(())
    }

    pub fn get_task(&self, task_id: &str) -> Result<Option<TaskRecord>, StoreError> {
        self.conn
            .query_row(
                "SELECT task_id, state, result_json, correlation_id FROM tasks WHERE task_id = ?1",
                params![task_id],
                |row| {
                    Ok(TaskRecord {
                        task_id: row.get(0)?,
                        state: row.get(1)?,
                        result_json: row.get(2)?,
                        correlation_id: row.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(StoreError::from)
    }

    /// Persist a task snapshot and append a task history record when the
    /// task is new or its state changes. The update is atomic.
    pub fn put_task(
        &mut self,
        task_id: &str,
        state: &str,
        result_json: Option<&str>,
        correlation_id: Option<&str>,
    ) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        let prior: Option<String> = tx
            .query_row(
                "SELECT state FROM tasks WHERE task_id = ?1",
                params![task_id],
                |row| row.get(0),
            )
            .optional()?;
        let stamp = now();
        if prior.is_none() {
            tx.execute(
                "INSERT INTO tasks(task_id, state, result_json, correlation_id, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
                params![task_id, state, result_json, correlation_id, stamp],
            )?;
            tx.execute(
                "INSERT INTO task_events(task_id, state, created_at) VALUES (?1, ?2, ?3)",
                params![task_id, state, stamp],
            )?;
        } else {
            let changed = prior.as_deref() != Some(state);
            tx.execute(
                "UPDATE tasks SET state = ?2, result_json = ?3, correlation_id = ?4, updated_at = ?5 WHERE task_id = ?1",
                params![task_id, state, result_json, correlation_id, stamp],
            )?;
            if changed {
                tx.execute(
                    "INSERT INTO task_events(task_id, state, created_at) VALUES (?1, ?2, ?3)",
                    params![task_id, state, stamp],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_tasks(&self) -> Result<Vec<TaskRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT task_id, state, result_json, correlation_id FROM tasks ORDER BY task_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(TaskRecord {
                task_id: row.get(0)?,
                state: row.get(1)?,
                result_json: row.get(2)?,
                correlation_id: row.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn task_events(&self, task_id: &str) -> Result<Vec<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT state FROM task_events WHERE task_id = ?1 ORDER BY sequence ASC")?;
        let rows = stmt
            .query_map(params![task_id], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(rows)
    }

    pub fn begin_operation(
        &mut self,
        operation_id: &str,
        request_hash: &str,
    ) -> Result<BeginOutcome, StoreError> {
        let existing: Option<(String, String, Option<String>)> = self
            .conn
            .query_row(
                "SELECT request_hash, status, result_json FROM operations WHERE operation_id = ?1",
                params![operation_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((hash, status, result_json)) = existing {
            if hash == request_hash {
                return Ok(BeginOutcome::Existing {
                    status,
                    result_json,
                });
            }
            return Ok(BeginOutcome::Conflict);
        }
        self.conn.execute(
            "INSERT INTO operations(operation_id, request_hash, status, result_json, created_at) VALUES (?1, ?2, 'RUNNING', NULL, ?3)",
            params![operation_id, request_hash, now()],
        )?;
        self.append_event(
            &format!("op-start-{operation_id}"),
            "operation_started",
            Some(operation_id),
            "{}",
        )?;
        Ok(BeginOutcome::Started)
    }

    pub fn complete_operation(
        &mut self,
        operation_id: &str,
        result_json: &str,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE operations SET status='COMPLETED', result_json=?2 WHERE operation_id=?1",
            params![operation_id, result_json],
        )?;
        self.append_event(
            &format!("op-done-{operation_id}"),
            "operation_completed",
            Some(operation_id),
            result_json,
        )?;
        Ok(())
    }

    /// Reconcile operations left RUNNING by a crash: never assume success.
    pub fn reconcile_interrupted_operations(&mut self) -> Result<usize, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT operation_id FROM operations WHERE status='RUNNING' ORDER BY operation_id",
        )?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        drop(stmt);
        for id in &ids {
            self.conn.execute(
                "UPDATE operations SET status='OUTCOME_UNKNOWN' WHERE operation_id=?1",
                params![id],
            )?;
            self.append_event(
                &format!("op-unknown-{id}"),
                "operation_outcome_unknown",
                Some(id),
                "{}",
            )?;
        }
        Ok(ids.len())
    }

    /// Append-only event log; duplicate event_id replay is idempotent.
    pub fn append_event(
        &mut self,
        event_id: &str,
        kind: &str,
        operation_id: Option<&str>,
        payload: &str,
    ) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "INSERT OR IGNORE INTO events(event_id, kind, operation_id, payload, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![event_id, kind, operation_id, payload, now()],
        )?;
        Ok(changed > 0)
    }

    pub fn events_after(&self, sequence: i64) -> Result<Vec<EventRecord>, StoreError> {
        self.events_after_limit(sequence, 1000)
    }

    /// Bounded replay page; callers paginate using the last returned sequence.
    pub fn events_after_limit(
        &self,
        sequence: i64,
        limit: i64,
    ) -> Result<Vec<EventRecord>, StoreError> {
        let limit = limit.clamp(1, 10_000);
        let mut stmt = self.conn.prepare(
            "SELECT sequence, event_id, kind, operation_id, payload FROM events WHERE sequence > ?1 ORDER BY sequence LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![sequence, limit], |row| {
                Ok(EventRecord {
                    sequence: row.get(0)?,
                    event_id: row.get(1)?,
                    kind: row.get(2)?,
                    operation_id: row.get(3)?,
                    payload: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn operation_ids(&self) -> Result<Vec<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT operation_id FROM operations ORDER BY created_at, operation_id")?;
        let ids = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(ids)
    }

    pub fn operation_status(
        &self,
        operation_id: &str,
    ) -> Result<Option<(String, Option<String>)>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT status, result_json FROM operations WHERE operation_id=?1",
                params![operation_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    pub fn record_backup_manifest(
        &mut self,
        manifest_id: &str,
        files_json: &str,
    ) -> Result<(), StoreError> {
        let state = self.verify_backup_manifest(files_json)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO backup_manifests(manifest_id, schema_version, state, files_json, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![manifest_id, SCHEMA_VERSION, state, files_json, now()],
        )?;
        Ok(())
    }

    pub fn verify_backup_manifest(&self, files_json: &str) -> Result<&'static str, StoreError> {
        let entries = parse_backup_manifest(files_json)?;
        for entry in entries {
            match fs::metadata(&entry.path) {
                Ok(meta) if meta.len() == entry.size => {}
                _ => return Ok("Inconsistent"),
            }
            match fs::read(&entry.path) {
                Ok(bytes) if sha256_hex(&bytes) == entry.sha256 => {}
                _ => return Ok("Inconsistent"),
            }
        }
        Ok("Consistent")
    }

    pub fn backup_manifest_state(&self, manifest_id: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT state FROM backup_manifests WHERE manifest_id=?1",
                params![manifest_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Load one durable domain aggregate snapshot.
    pub fn get_aggregate(
        &self,
        kind: &str,
        aggregate_id: &str,
    ) -> Result<Option<AggregateRecord>, StoreError> {
        self.conn
            .query_row(
                "SELECT kind, aggregate_id, version, state_json, updated_at FROM domain_aggregates WHERE kind=?1 AND aggregate_id=?2",
                params![kind, aggregate_id],
                |row| {
                    Ok(AggregateRecord {
                        kind: row.get(0)?,
                        aggregate_id: row.get(1)?,
                        version: row.get::<_, i64>(2)?.max(0) as u64,
                        state_json: row.get(3)?,
                        updated_at: row.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(StoreError::from)
    }

    /// Compare-and-swap save for a domain aggregate. Version 0 means absent.
    pub fn save_aggregate(
        &mut self,
        kind: &str,
        aggregate_id: &str,
        expected_version: u64,
        state_json: &str,
    ) -> Result<u64, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<i64> = tx
            .query_row(
                "SELECT version FROM domain_aggregates WHERE kind=?1 AND aggregate_id=?2",
                params![kind, aggregate_id],
                |row| row.get(0),
            )
            .optional()?;
        let actual = current.unwrap_or(0).max(0) as u64;
        if actual != expected_version {
            return Err(StoreError::RevisionConflict {
                expected: expected_version,
                actual,
            });
        }
        if current.is_none() {
            tx.execute(
                "INSERT INTO domain_aggregates(kind, aggregate_id, version, state_json, updated_at) VALUES (?1, ?2, 1, ?3, ?4)",
                params![kind, aggregate_id, state_json, now()],
            )?;
        } else {
            let changed = tx.execute(
                "UPDATE domain_aggregates SET version=?1, state_json=?2, updated_at=?3 WHERE kind=?4 AND aggregate_id=?5 AND version=?6",
                params![(actual + 1) as i64, state_json, now(), kind, aggregate_id, actual as i64],
            )?;
            if changed != 1 {
                return Err(StoreError::RevisionConflict {
                    expected: expected_version,
                    actual,
                });
            }
        }
        tx.commit()?;
        Ok(actual + 1)
    }

    /// Atomically apply partitioned control-state writes and advance the control revision.
    pub fn save_partitioned_control_state(
        &mut self,
        expected_revision: u64,
        control_state_json: &str,
        writes: &[AggregateWrite],
    ) -> Result<u64, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<i64> = tx
            .query_row("SELECT revision FROM control_state WHERE id=1", [], |row| {
                row.get(0)
            })
            .optional()?;
        let actual = current.unwrap_or(0).max(0) as u64;
        if actual != expected_revision {
            return Err(StoreError::RevisionConflict {
                expected: expected_revision,
                actual,
            });
        }
        for write in writes {
            match write {
                AggregateWrite::Upsert {
                    kind,
                    aggregate_id,
                    state_json,
                } => {
                    let version: Option<i64> = tx
                        .query_row(
                            "SELECT version FROM domain_aggregates WHERE kind=?1 AND aggregate_id=?2",
                            params![kind, aggregate_id],
                            |row| row.get(0),
                        )
                        .optional()?;
                    match version {
                        None => {
                            tx.execute(
                                "INSERT INTO domain_aggregates(kind, aggregate_id, version, state_json, updated_at) VALUES (?1, ?2, 1, ?3, ?4)",
                                params![kind, aggregate_id, state_json, now()],
                            )?;
                        }
                        Some(v) => {
                            let next = v.max(0) + 1;
                            tx.execute(
                                "UPDATE domain_aggregates SET version=?1, state_json=?2, updated_at=?3 WHERE kind=?4 AND aggregate_id=?5",
                                params![next, state_json, now(), kind, aggregate_id],
                            )?;
                        }
                    }
                }
                AggregateWrite::Delete { kind, aggregate_id } => {
                    tx.execute(
                        "DELETE FROM domain_aggregates WHERE kind=?1 AND aggregate_id=?2",
                        params![kind, aggregate_id],
                    )?;
                }
            }
        }
        let next = actual + 1;
        match current {
            None => {
                tx.execute(
                    "INSERT INTO control_state(id, revision, state_json, updated_at) VALUES (1, 1, ?1, ?2)",
                    params![control_state_json, now()],
                )?;
            }
            Some(_) => {
                let changed = tx.execute(
                    "UPDATE control_state SET revision=?1, state_json=?2, updated_at=?3 WHERE id=1 AND revision=?4",
                    params![next as i64, control_state_json, now(), actual as i64],
                )?;
                if changed != 1 {
                    return Err(StoreError::RevisionConflict {
                        expected: expected_revision,
                        actual,
                    });
                }
            }
        }
        tx.commit()?;
        Ok(next)
    }

    /// List aggregate snapshots of a kind ordered by aggregate id.
    pub fn list_aggregates(&self, kind: &str) -> Result<Vec<AggregateRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT kind, aggregate_id, version, state_json, updated_at FROM domain_aggregates WHERE kind=?1 ORDER BY aggregate_id",
        )?;
        let rows = stmt.query_map(params![kind], |row| {
            Ok(AggregateRecord {
                kind: row.get(0)?,
                aggregate_id: row.get(1)?,
                version: row.get::<_, i64>(2)?.max(0) as u64,
                state_json: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Single authoritative server control state: row id=1, monotonic revision.
    pub fn load_control_state(&self) -> Result<Option<(u64, String)>, StoreError> {
        let row: Option<(i64, String)> = self
            .conn
            .query_row(
                "SELECT revision, state_json FROM control_state WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(row.map(|(r, j)| (r.max(0) as u64, j)))
    }

    /// Compare-and-swap save: callers must present the last observed revision.
    pub fn save_control_state(
        &mut self,
        expected_revision: u64,
        state_json: &str,
    ) -> Result<u64, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<i64> = tx
            .query_row("SELECT revision FROM control_state WHERE id=1", [], |row| {
                row.get(0)
            })
            .optional()?;
        let next = match current {
            None => {
                if expected_revision != 0 {
                    return Err(StoreError::RevisionConflict {
                        expected: expected_revision,
                        actual: 0,
                    });
                }
                tx.execute(
                    "INSERT INTO control_state(id, revision, state_json, updated_at) VALUES (1, 1, ?1, ?2)",
                    params![state_json, now()],
                )?;
                1
            }
            Some(actual) => {
                let actual = actual as u64;
                if actual != expected_revision {
                    return Err(StoreError::RevisionConflict {
                        expected: expected_revision,
                        actual,
                    });
                }
                let changed = tx.execute(
                    "UPDATE control_state SET revision=?1, state_json=?2, updated_at=?3 WHERE id=1 AND revision=?4",
                    params![(actual + 1) as i64, state_json, now(), actual as i64],
                )?;
                if changed != 1 {
                    return Err(StoreError::RevisionConflict {
                        expected: expected_revision,
                        actual,
                    });
                }
                actual + 1
            }
        };
        tx.commit()?;
        Ok(next)
    }

    /// Consistent SQLite snapshot of the control database (WAL-safe).
    pub fn backup_to(&self, dest: &Path) -> Result<(), StoreError> {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        if dest.exists() {
            fs::remove_file(dest)?;
        }
        let dest_str = dest.to_string_lossy().to_string();
        self.conn.execute("VACUUM INTO ?1", params![dest_str])?;
        Ok(())
    }

    pub fn mark_operation_completed(
        &mut self,
        operation_id: &str,
        result_json: &str,
    ) -> Result<(), StoreError> {
        self.complete_operation(operation_id, result_json)
    }

    pub fn mark_operation_failed(
        &mut self,
        operation_id: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        let payload = format!("{{\"error\":\"{}\"}}", reason.replace('"', "\\\""));
        self.conn.execute(
            "UPDATE operations SET status='FAILED', result_json=?2 WHERE operation_id=?1",
            params![operation_id, payload],
        )?;
        self.append_event(
            &format!("op-failed-{operation_id}"),
            "operation_failed",
            Some(operation_id),
            &payload,
        )?;
        Ok(())
    }

    pub fn mark_operation_unknown(
        &mut self,
        operation_id: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        let payload = format!("{{\"unknown_reason\":\"{}\"}}", reason.replace('"', "\\\""));
        self.conn.execute(
            "UPDATE operations SET status='OUTCOME_UNKNOWN', result_json=?2 WHERE operation_id=?1",
            params![operation_id, payload],
        )?;
        self.append_event(
            &format!("op-unknown-note-{operation_id}"),
            "operation_outcome_unknown",
            Some(operation_id),
            &payload,
        )?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeOutcome {
    ObservedCompleted(String),
    ObservedFailed(String),
    Unknown(String),
}

/// OS-level file lock used for Instance, Branch and Session lock layers.
/// Lock is held by the open file descriptor and released on drop/crash.
#[derive(Debug)]
pub struct FileLock {
    file: fs::File,
    path: std::path::PathBuf,
}

impl FileLock {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        if let Some(paths) = LOCK_REGISTRY.get() {
            if let Ok(mut set) = paths.lock() {
                set.remove(&self.path);
            }
        }
        let _ = self.file.unlock();
    }
}

static LOCK_REGISTRY: OnceLock<Mutex<HashSet<std::path::PathBuf>>> = OnceLock::new();

fn lock_registry() -> &'static Mutex<HashSet<std::path::PathBuf>> {
    LOCK_REGISTRY.get_or_init(|| Mutex::new(HashSet::new()))
}

/// OS-level file lock with an in-process registry so a second handle in the
/// same process also sees LOCK_BUSY (flock is per open-file-description on
/// some platforms). Released on drop or process crash.
pub fn acquire_file_lock(path: &Path) -> Result<FileLock, StoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let canonical_parent = path
        .parent()
        .and_then(|p| fs::canonicalize(p).ok())
        .unwrap_or_default();
    let normalized = canonical_parent.join(path.file_name().unwrap_or_default());
    {
        let mut set = lock_registry()
            .lock()
            .map_err(|_| StoreError::LockBusy("lock registry poisoned".into()))?;
        if !set.insert(normalized.clone()) {
            return Err(StoreError::LockBusy(format!(
                "lock already held: {}",
                normalized.display()
            )));
        }
    }
    let file = match fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(&normalized)
    {
        Ok(f) => f,
        Err(e) => {
            lock_registry().lock().ok().map(|mut s| {
                s.remove(&normalized);
            });
            return Err(StoreError::Io(e));
        }
    };
    match file.try_lock() {
        Ok(()) => Ok(FileLock {
            file,
            path: normalized,
        }),
        Err(fs::TryLockError::WouldBlock) => {
            lock_registry().lock().ok().map(|mut s| {
                s.remove(&normalized);
            });
            Err(StoreError::LockBusy(format!(
                "lock already held by another process: {}",
                normalized.display()
            )))
        }
        Err(fs::TryLockError::Error(e)) => {
            lock_registry().lock().ok().map(|mut s| {
                s.remove(&normalized);
            });
            Err(StoreError::Io(e))
        }
    }
}

/// Restore a SQLite database from a verified backup even when the live file
/// is corrupted/unopenable (disk-full or interrupted write recovery).
pub fn restore_database_from_backup(
    live_path: &Path,
    backup_path: &Path,
) -> Result<(), StoreError> {
    let backup = Connection::open(backup_path)?;
    let ok: String = backup.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if ok != "ok" {
        return Err(StoreError::Integrity(
            "backup integrity_check failed".into(),
        ));
    }
    drop(backup);
    Ok(atomic_copy_replace(backup_path, live_path)?)
}

fn unique_restore_tmp(dst: &Path, attempt: u32) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let name = dst.file_name().and_then(|n| n.to_str()).unwrap_or("state");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    dst.with_file_name(format!(
        ".{name}.{}.{}.{}.restore.tmp",
        std::process::id(),
        nanos,
        NEXT.fetch_add(1, Ordering::Relaxed) + u64::from(attempt)
    ))
}

fn create_restore_tmp(dst: &Path) -> std::io::Result<(PathBuf, fs::File)> {
    for attempt in 0..8 {
        let tmp = unique_restore_tmp(dst, attempt);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate a unique restore temporary file",
    ))
}

fn atomic_copy_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    let (tmp, mut output) = create_restore_tmp(dst)?;
    let result = (|| {
        let mut input = fs::File::open(src)?;
        std::io::copy(&mut input, &mut output)?;
        output.sync_all()?;
        drop(output);
        replace_file(&tmp, dst)?;
        remove_sqlite_sidecars(dst)?;
        sync_parent(dst)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn remove_sqlite_sidecars(dst: &Path) -> std::io::Result<()> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = dst.as_os_str().to_os_string();
        sidecar.push(suffix);
        match fs::remove_file(PathBuf::from(sidecar)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn sync_parent(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let dir = fs::File::open(parent_dir(path))?;
        dir.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn replace_file(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    if dst.exists() {
        fs::remove_file(dst)?;
    }
    fs::rename(tmp, dst)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

struct BackupFile {
    path: String,
    size: u64,
    sha256: String,
}

fn parse_backup_manifest(text: &str) -> Result<Vec<BackupFile>, StoreError> {
    // Array of {"path","size","sha256"} objects; path-only manifests lack integrity data.
    let trimmed = text.trim();
    if !trimmed.starts_with('[') || !trimmed.ends_with(']') {
        return Err(StoreError::Json("expected backup manifest array".into()));
    }
    let inner = trimmed[1..trimmed.len() - 1].trim();
    if inner.is_empty() {
        return Ok(vec![]);
    }
    let mut out = Vec::new();
    for part in inner.split('}') {
        let part = part.trim().trim_start_matches(',').trim();
        if part.is_empty() {
            continue;
        }
        let obj = part
            .strip_prefix('{')
            .ok_or_else(|| StoreError::Json("expected backup manifest object".into()))?;
        let mut path = None;
        let mut size = None;
        let mut sha = None;
        for field in obj.split(',') {
            let (k, v) = field
                .split_once(':')
                .ok_or_else(|| StoreError::Json("bad manifest field".into()))?;
            let k = k.trim().trim_matches('"');
            let v = v.trim();
            match k {
                "path" => path = Some(v.trim_matches('"').to_string()),
                "size" => {
                    size = Some(
                        v.parse::<u64>()
                            .map_err(|_| StoreError::Json("bad size".into()))?,
                    )
                }
                "sha256" => sha = Some(v.trim_matches('"').to_string()),
                _ => {}
            }
        }
        let path = path.ok_or_else(|| StoreError::Json("manifest missing path".into()))?;
        let size = size.ok_or_else(|| StoreError::Json("manifest missing size".into()))?;
        let sha256 = sha.ok_or_else(|| StoreError::Json("manifest missing sha256".into()))?;
        if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(StoreError::Json("manifest bad sha256".into()));
        }
        out.push(BackupFile { path, size, sha256 });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lo-state-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("state.sqlite")
    }

    #[test]
    fn migration_backup_and_forward_recovery() {
        let db = temp_path("migrate");
        let backup = db.parent().unwrap().join("backup.sqlite");
        let mut store = Store::open(&db).unwrap();
        assert_eq!(store.schema_version().unwrap(), 0);
        // Simulate pre-v1 control-state database with legacy table.
        store.conn.execute_batch("CREATE TABLE legacy_data(id INTEGER PRIMARY KEY, v TEXT); INSERT INTO legacy_data(v) VALUES ('keep');").unwrap();
        let report = store.migrate_with_backup(Some(&backup)).unwrap();
        assert_eq!(report.from_version, 0);
        assert_eq!(report.to_version, 4);
        assert!(report.integrity_ok);
        assert!(backup.exists());
        assert_eq!(store.schema_version().unwrap(), 4);
        let v: String = store
            .conn
            .query_row("SELECT v FROM legacy_data", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, "keep");
        let again = store.migrate_with_backup(Some(&backup)).unwrap();
        assert_eq!(again.from_version, 4);
        assert_eq!(again.to_version, 4);
    }

    #[test]
    fn failed_migration_rolls_back_and_restore_works() {
        let db = temp_path("rollback");
        let backup = db.parent().unwrap().join("backup.sqlite");
        let mut store = Store::open(&db).unwrap();
        store.conn.execute_batch("CREATE TABLE legacy_data(id INTEGER PRIMARY KEY, v TEXT); INSERT INTO legacy_data(v) VALUES ('keep');").unwrap();
        // Create a valid backup first.
        let report = store.migrate_with_backup(Some(&backup)).unwrap();
        assert!(report.integrity_ok);
        let mut store2 = Store::open(&db).unwrap();
        let before = store2.schema_version().unwrap();
        // On a fresh legacy DB, a failing bad migration leaves version 0.
        let db_bad = temp_path("rollback-bad");
        let mut bad = Store::open(&db_bad).unwrap();
        bad.conn
            .execute_batch("CREATE TABLE legacy_data(id INTEGER PRIMARY KEY);")
            .unwrap();
        let failed = bad.apply_bad_migration_for_test("THIS IS NOT SQL;");
        assert!(failed.is_err());
        assert_eq!(bad.schema_version().unwrap(), 0);
        drop(store);
        // Restore from a valid backup works.
        store2.restore_from_backup(&backup).unwrap();
        assert_eq!(before, 4);
        assert!(store2.integrity_check().unwrap());
    }

    #[test]
    fn tasks_persist_state_and_history() {
        let mut store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        store.put_task("task-1", "CREATED", None, None).unwrap();
        store
            .put_task("task-1", "CREATED", Some("\"ok\""), Some("corr"))
            .unwrap();
        let rec = store.get_task("task-1").unwrap().unwrap();
        assert_eq!(rec.state, "CREATED");
        assert_eq!(rec.result_json.as_deref(), Some("\"ok\""));
        assert_eq!(rec.correlation_id.as_deref(), Some("corr"));
        assert_eq!(store.task_events("task-1").unwrap(), vec!["CREATED"]);
        store
            .put_task("task-1", "RUNNING", None, Some("corr"))
            .unwrap();
        assert_eq!(
            store.task_events("task-1").unwrap(),
            vec!["CREATED", "RUNNING"]
        );
    }

    #[test]
    fn v1_database_migrates_to_v3_without_losing_data() {
        let db = temp_path("v1-to-v2");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(SCHEMA_V1_SQL).unwrap();
            conn.execute(
                "INSERT INTO operations(operation_id, request_hash, status, result_json, created_at) VALUES ('op-v1','hash','COMPLETED','{}','1')",
                [],
            )
            .unwrap();
            conn.execute_batch("PRAGMA user_version = 1;").unwrap();
        }
        let mut store = Store::open(&db).unwrap();
        let report = store.migrate().unwrap();
        assert_eq!(report.from_version, 1);
        assert_eq!(report.to_version, 4);
        assert_eq!(store.schema_version().unwrap(), 4);
        assert_eq!(
            store.operation_status("op-v1").unwrap().unwrap().0,
            "COMPLETED"
        );
        store.put_task("task-new", "CREATED", None, None).unwrap();
        assert!(store.get_task("task-new").unwrap().is_some());
    }

    #[test]
    fn idempotency_and_crash_reconciliation() {
        let mut store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let h = hash_request(b"payload");
        assert_eq!(
            store.begin_operation("op1", &h).unwrap(),
            BeginOutcome::Started
        );
        store.complete_operation("op1", "{\"n\":1}").unwrap();
        assert_eq!(
            store.begin_operation("op1", &h).unwrap(),
            BeginOutcome::Existing {
                status: "COMPLETED".into(),
                result_json: Some("{\"n\":1}".into())
            }
        );
        assert_eq!(
            store.begin_operation("op1", "other").unwrap(),
            BeginOutcome::Conflict
        );

        assert_eq!(
            store.begin_operation("op2", &h).unwrap(),
            BeginOutcome::Started
        );
        let reconciled = store.reconcile_interrupted_operations().unwrap();
        assert_eq!(reconciled, 1);
        assert_eq!(
            store.operation_status("op2").unwrap().unwrap().0,
            "OUTCOME_UNKNOWN"
        );
        let events = store.events_after(0).unwrap();
        assert!(events.iter().any(|e| e.event_id == "op-unknown-op2"));
        // Reconcile is idempotent.
        assert_eq!(store.reconcile_interrupted_operations().unwrap(), 0);
    }

    #[test]
    fn events_are_append_only_and_replay_idempotent() {
        let mut store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        assert!(store.append_event("e1", "test", None, "{}").unwrap());
        assert!(!store.append_event("e1", "test", None, "{}").unwrap());
        assert_eq!(store.events_after(0).unwrap().len(), 1);
        let update = store
            .conn
            .execute("UPDATE events SET kind='changed' WHERE event_id='e1'", []);
        assert!(update.is_err());
        let delete = store
            .conn
            .execute("DELETE FROM events WHERE event_id='e1'", []);
        assert!(delete.is_err());
    }

    #[test]
    fn backup_manifest_detects_inconsistency() {
        let mut store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let dir = temp_path("manifest");
        let root = dir.parent().unwrap();
        let f = root.join("repo.sqlite");
        fs::write(&f, b"content").unwrap();
        let path = f.display().to_string().replace('\\', "\\\\");
        let files = format!(
            "[{{\"path\":\"{}\",\"size\":7,\"sha256\":\"{}\"}}]",
            path,
            sha256_hex(b"content")
        );
        store.record_backup_manifest("m1", &files).unwrap();
        assert_eq!(
            store.backup_manifest_state("m1").unwrap().as_deref(),
            Some("Consistent")
        );
        fs::write(&f, b"tampered").unwrap();
        let state = store.verify_backup_manifest(&files).unwrap();
        assert_eq!(state, "Inconsistent");
        let legacy = format!("[\"{}\"]", path);
        assert!(store.verify_backup_manifest(&legacy).is_err());
        assert!(parse_backup_manifest("not json").is_err());
    }
    #[test]
    fn control_state_roundtrip_revision_conflict_and_backup() {
        let dir = std::env::temp_dir().join(format!("lo-store-control-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("state.db");
        let mut store = Store::open(&db).unwrap();
        store.migrate().unwrap();
        assert!(store.load_control_state().unwrap().is_none());
        assert_eq!(store.save_control_state(0, "{\"v\":1}").unwrap(), 1);
        assert_eq!(
            store.load_control_state().unwrap(),
            Some((1, "{\"v\":1}".into()))
        );
        assert!(matches!(
            store.save_control_state(0, "{\"v\":2}"),
            Err(StoreError::RevisionConflict {
                expected: 0,
                actual: 1
            })
        ));
        assert_eq!(store.save_control_state(1, "{\"v\":2}").unwrap(), 2);
        let backup = dir.join("backup.db");
        store.backup_to(&backup).unwrap();
        let restored = Store::open(&backup).unwrap();
        assert_eq!(
            restored.load_control_state().unwrap(),
            Some((2, "{\"v\":2}".into()))
        );
        assert!(restored.integrity_check().unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn v3_database_migrates_to_v4_without_losing_data() {
        let db = temp_path("v3-to-v4");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(SCHEMA_V1_SQL).unwrap();
            conn.execute_batch(SCHEMA_V2_SQL).unwrap();
            conn.execute_batch(SCHEMA_V3_SQL).unwrap();
            for v in [1, 2, 3] {
                conn.execute(
                    "INSERT OR REPLACE INTO schema_migrations(version, applied_at, description) VALUES (?1, '1', 'v3 fixture')",
                    [v],
                )
                .unwrap();
            }
            conn.execute(
                "INSERT INTO control_state(id, revision, state_json, updated_at) VALUES (1, 7, '{}', '1')",
                [],
            )
            .unwrap();
            conn.execute_batch("PRAGMA user_version = 3;").unwrap();
        }
        let mut store = Store::open(&db).unwrap();
        let report = store.migrate().unwrap();
        assert_eq!(report.from_version, 3);
        assert_eq!(report.to_version, 4);
        assert_eq!(store.schema_version().unwrap(), 4);
        let (revision, _) = store.load_control_state().unwrap().unwrap();
        assert_eq!(revision, 7);
        assert_eq!(
            store
                .save_aggregate("repository", "repo-v4", 0, "{}")
                .unwrap(),
            1
        );
        assert_eq!(
            store
                .get_aggregate("repository", "repo-v4")
                .unwrap()
                .unwrap()
                .version,
            1
        );
    }

    #[test]
    fn aggregate_cas_persists_versions_and_lists_kinds() {
        let mut store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        assert_eq!(store.schema_version().unwrap(), 4);
        assert!(store
            .get_aggregate("repository", "repo-1")
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .save_aggregate("repository", "repo-1", 0, "{\"name\":\"a\"}")
                .unwrap(),
            1
        );
        let rec = store
            .get_aggregate("repository", "repo-1")
            .unwrap()
            .unwrap();
        assert_eq!(rec.version, 1);
        assert_eq!(rec.state_json, "{\"name\":\"a\"}");
        assert_eq!(
            store
                .save_aggregate("repository", "repo-1", 1, "{\"name\":\"b\"}")
                .unwrap(),
            2
        );
        assert!(matches!(
            store.save_aggregate("repository", "repo-1", 1, "{}"),
            Err(StoreError::RevisionConflict {
                expected: 1,
                actual: 2
            })
        ));
        assert_eq!(
            store
                .save_aggregate("repository", "repo-2", 0, "{}")
                .unwrap(),
            1
        );
        let rows = store.list_aggregates("repository").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].aggregate_id, "repo-1");
        assert_eq!(rows[1].aggregate_id, "repo-2");
    }

    #[test]
    fn partitioned_control_state_applies_writes_atomically_with_revision_cas() {
        let mut store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let writes = vec![
            AggregateWrite::Upsert {
                kind: "control.identity".into(),
                aggregate_id: "id-1".into(),
                state_json: "{\"status\":\"ACTIVE\"}".into(),
            },
            AggregateWrite::Upsert {
                kind: "control.meta".into(),
                aggregate_id: "state".into(),
                state_json: "\"partitioned-v1\"".into(),
            },
        ];
        assert_eq!(
            store
                .save_partitioned_control_state(0, "{\"next_id\":2}", &writes)
                .unwrap(),
            1
        );
        assert_eq!(
            store
                .get_aggregate("control.identity", "id-1")
                .unwrap()
                .unwrap()
                .version,
            1
        );
        assert!(matches!(
            store.save_partitioned_control_state(0, "{}", &[]),
            Err(StoreError::RevisionConflict {
                expected: 0,
                actual: 1
            })
        ));
        let update = vec![
            AggregateWrite::Upsert {
                kind: "control.identity".into(),
                aggregate_id: "id-1".into(),
                state_json: "{\"status\":\"REVOKED\"}".into(),
            },
            AggregateWrite::Delete {
                kind: "control.identity".into(),
                aggregate_id: "missing".into(),
            },
        ];
        assert_eq!(
            store
                .save_partitioned_control_state(1, "{\"next_id\":3}", &update)
                .unwrap(),
            2
        );
        let rec = store
            .get_aggregate("control.identity", "id-1")
            .unwrap()
            .unwrap();
        assert_eq!(rec.version, 2);
        assert_eq!(rec.state_json, "{\"status\":\"REVOKED\"}");
        assert_eq!(
            store.load_control_state().unwrap(),
            Some((2, "{\"next_id\":3}".into()))
        );
        assert_eq!(store.list_aggregates("control.identity").unwrap().len(), 1);
    }

    #[test]
    fn backup_captures_partitioned_aggregates_and_restores_valid_schema() {
        let dir =
            std::env::temp_dir().join(format!("lo-store-aggregate-backup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("state.db");
        let backup = dir.join("backup").join("state.db");
        let mut store = Store::open(&db).unwrap();
        store.migrate().unwrap();
        let writes = vec![
            AggregateWrite::Upsert {
                kind: "control.repo".into(),
                aggregate_id: "repo-backup".into(),
                state_json: "{\"name\":\"backup-repo\"}".into(),
            },
            AggregateWrite::Upsert {
                kind: "control.identity".into(),
                aggregate_id: "id-backup".into(),
                state_json: "{\"subject\":\"alice\"}".into(),
            },
        ];
        store
            .save_partitioned_control_state(0, "{\"next_id\":7}", &writes)
            .unwrap();
        store.backup_to(&backup).unwrap();
        let restored = Store::open(&backup).unwrap();
        assert!(restored.integrity_check().unwrap());
        assert_eq!(restored.schema_version().unwrap(), 4);
        assert_eq!(
            restored.load_control_state().unwrap(),
            Some((1, "{\"next_id\":7}".into()))
        );
        let repo = restored
            .get_aggregate("control.repo", "repo-backup")
            .unwrap()
            .expect("repo aggregate restored from backup");
        assert_eq!(repo.version, 1);
        assert!(repo.state_json.contains("backup-repo"));
        let identity = restored
            .get_aggregate("control.identity", "id-backup")
            .unwrap()
            .expect("identity aggregate restored from backup");
        assert!(identity.state_json.contains("alice"));
        assert_eq!(restored.list_aggregates("control.repo").unwrap().len(), 1);
        assert_eq!(
            restored.list_aggregates("control.identity").unwrap().len(),
            1
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;

    #[test]
    fn restore_removes_stale_sqlite_sidecars_and_handles_relative_parent() {
        let db = std::env::temp_dir().join(format!(
            "lo-state-restore-sidecars-{}/state.sqlite",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(db.parent().unwrap());
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let backup = db.parent().unwrap().join("backup.sqlite");
        let mut store = Store::open(&db).unwrap();
        store.migrate().unwrap();
        store.put_task("from-backup", "DONE", None, None).unwrap();
        store.backup_to(&backup).unwrap();
        drop(store);
        let mut wal = db.as_os_str().to_os_string();
        wal.push("-wal");
        let mut shm = db.as_os_str().to_os_string();
        shm.push("-shm");
        fs::write(PathBuf::from(&wal), b"stale wal").unwrap();
        fs::write(PathBuf::from(&shm), b"stale shm").unwrap();
        restore_database_from_backup(&db, &backup).unwrap();
        assert!(!PathBuf::from(&wal).exists());
        assert!(!PathBuf::from(&shm).exists());
        let reopened = Store::open(&db).unwrap();
        assert!(reopened.get_task("from-backup").unwrap().is_some());
        assert_eq!(parent_dir(Path::new("state.sqlite")), Path::new("."));
        sync_parent(Path::new("state.sqlite")).unwrap();
        let _ = fs::remove_dir_all(db.parent().unwrap());
    }
}
