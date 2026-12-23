// SPDX-License-Identifier: AGPL-3.0-only
//! A stopped device's database, read without changing it. The writer lock is
//! held for as long as this value lives, so Core cannot start meanwhile and
//! every other file read in that time belongs to the same moment.
use super::*;

/// Record counts used to compare a backup with what was restored from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    pub messages: u64,
    pub deleted_messages: u64,
    pub calls: u64,
    pub sent_messages: u64,
    pub clients: u64,
}
impl Counts {
    pub(super) fn read(connection: &Connection) -> Result<Self> {
        let count = |table: &str| -> Result<u64> {
            let sql = format!("SELECT COUNT(*) FROM {table}");
            let n: i64 = connection.query_row(&sql, [], |r| r.get(0))?;
            Ok(n as u64)
        };
        Ok(Self {
            messages: count("inbox")?,
            deleted_messages: count("inbox_tombstones")?,
            calls: count("calls")?,
            sent_messages: count("sms_operations")?,
            clients: count("principals")?,
        })
    }
}

pub struct Frozen {
    connection: Connection,
    _lock: WriterLock,
}
impl Frozen {
    pub fn open(directory: impl AsRef<Path>) -> Result<Self> {
        let directory = directory.as_ref();
        private_directory(directory)?;
        reject_links(directory)?;
        let path = directory.join("store.sqlite3");
        // Never create a database, and never export a half-finished restore.
        if !fs::symlink_metadata(&path)?.is_file() || directory.join(".restore-pending").exists() {
            return Err(Error::Corrupt);
        }
        let lock = private_file(&directory.join(".writer.lock"), false)?;
        lock.try_lock_exclusive().map_err(|_| Error::AlreadyOpen)?;
        let lock = WriterLock(lock);
        let connection = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        connection.execute_batch("PRAGMA trusted_schema=OFF;")?;
        let app: i64 = connection.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if app != APP_ID {
            return Err(Error::ForeignDatabase);
        }
        if version > SCHEMA {
            return Err(Error::NewerSchema);
        }
        // Older layouts lack tables counted here. Core upgrades them when it starts.
        if version < SCHEMA {
            return Err(Error::InvalidTransition);
        }
        let integrity: String = connection.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if integrity != "ok" {
            return Err(Error::Corrupt);
        }
        Ok(Self {
            connection,
            _lock: lock,
        })
    }
    /// Writes `backup.sqlite3`, including everything still in the write-ahead log.
    pub fn backup(&self, directory: impl AsRef<Path>) -> Result<()> {
        backup(&self.connection, directory.as_ref())
    }
    pub fn realm(&self) -> Result<String> {
        Ok(cursor(&self.connection)?.db_epoch)
    }
    pub fn identity(&self) -> Result<Option<[u8; 32]>> {
        let key: Option<Vec<u8>> = self
            .connection
            .query_row(
                "SELECT public_key FROM device_identity WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        key.map(|k| k.try_into().map_err(|_| Error::Corrupt))
            .transpose()
    }
    pub fn principal(&self, key: [u8; 32]) -> Result<Option<rustsimhub_policy::Principal>> {
        auth::principal(&self.connection, &key)
    }
    pub fn counts(&self) -> Result<Counts> {
        Counts::read(&self.connection)
    }
}
impl Handle {
    pub fn counts(&self) -> Result<Counts> {
        self.call(|db| Counts::read(&db.connection))
    }
}
