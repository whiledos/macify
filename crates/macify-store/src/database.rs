//! A SQLite database with a format version. Its migrations run in order, each in a transaction of its own; before
//! an existing database is changed, a copy of it is made next to it.

use std::{
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::Connection;

#[derive(Debug)]
pub enum Error {
    Sql(rusqlite::Error),
    Io(std::io::Error),
    /// The database was written by a newer Macify; it is left as it is.
    Newer { found: u32, known: u32 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Sql(error) => write!(f, "database: {error}"),
            Error::Io(error) => write!(f, "{error}"),
            Error::Newer { found, known } => {
                write!(f, "the data was saved by a newer Macify (format {found}; this one knows {known}) and was left unchanged")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Error::Sql(error)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}

pub struct Database {
    connection: Connection,
}

/// Where the copy made before migrating from format `from` goes: `notes.db` -> `notes.v1.bak.db`.
pub fn backup_path(path: &Path, from: u32) -> PathBuf {
    path.with_extension(format!("v{from}.bak.db"))
}

impl Database {
    /// Open (or create) the database at `path` and bring it to the newest format: `migrations[n]` takes it from
    /// format `n` to format `n + 1`.
    pub fn open(path: &Path, migrations: &[&str]) -> Result<Self, Error> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        let known = migrations.len() as u32;
        let found: u32 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if found > known {
            return Err(Error::Newer { found, known });
        }
        // readers do not wait for the writer, and a crash cannot leave half a transaction
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "foreign_keys", true)?;
        if found < known && found > 0 {
            copy(&connection, &backup_path(path, found))?;
        }
        for (index, migration) in migrations.iter().enumerate().skip(found as usize) {
            let transaction = connection.transaction()?;
            transaction.execute_batch(migration)?;
            transaction.pragma_update(None, "user_version", index as u32 + 1)?;
            transaction.commit()?;
        }
        Ok(Self { connection })
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    pub fn connection_mut(&mut self) -> &mut Connection {
        &mut self.connection
    }

    pub fn format(&self) -> Result<u32, Error> {
        Ok(self.connection.query_row("PRAGMA user_version", [], |row| row.get(0))?)
    }

    /// A consistent copy of the whole database at `to` (replacing it), safe while it is in use.
    pub fn back_up(&self, to: &Path) -> Result<(), Error> {
        copy(&self.connection, to)
    }
}

fn copy(connection: &Connection, to: &Path) -> Result<(), Error> {
    // VACUUM INTO refuses an existing file, and a crash during it must not cost the previous copy
    let mut partial = to.as_os_str().to_os_string();
    partial.push(".part");
    let partial = PathBuf::from(partial);
    let _ = std::fs::remove_file(&partial);
    connection.execute("VACUUM INTO ?1", [partial.to_string_lossy().as_ref()])?;
    std::fs::rename(&partial, to)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Scratch;

    const V1: &str = "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL);";
    const V2: &str = "ALTER TABLE notes ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;";

    fn bodies(database: &Database) -> Vec<String> {
        let mut query = database.connection().prepare("SELECT body FROM notes ORDER BY id").unwrap();
        query.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect()
    }

    #[test]
    fn migrations_run_once_and_keep_the_data() {
        let scratch = Scratch::new("migrate");
        let path = scratch.0.join("notes.db");
        {
            let database = Database::open(&path, &[V1]).unwrap();
            database.connection().execute("INSERT INTO notes (body) VALUES ('keep me')", []).unwrap();
        }
        let database = Database::open(&path, &[V1, V2]).unwrap();
        assert_eq!(database.format().unwrap(), 2);
        assert_eq!(bodies(&database), ["keep me"]);
        drop(database);
        // opening again changes nothing
        assert_eq!(bodies(&Database::open(&path, &[V1, V2]).unwrap()), ["keep me"]);
        // the copy from before the migration is a whole database in the old format
        let old = Database::open(&backup_path(&path, 1), &[V1]).unwrap();
        assert_eq!((old.format().unwrap(), bodies(&old)), (1, vec!["keep me".to_owned()]));
    }

    #[test]
    fn a_failing_migration_changes_nothing() {
        let scratch = Scratch::new("broken");
        let path = scratch.0.join("notes.db");
        drop(Database::open(&path, &[V1]).unwrap());
        let broken = "CREATE TABLE other (x); SELECT nonsense FROM nowhere;";
        assert!(Database::open(&path, &[V1, broken]).is_err());
        let database = Database::open(&path, &[V1]).unwrap();
        assert_eq!(database.format().unwrap(), 1);
        let tables: i64 = database
            .connection()
            .query_row("SELECT count(*) FROM sqlite_master WHERE name = 'other'", [], |row| row.get(0))
            .unwrap();
        assert_eq!(tables, 0, "the transaction was rolled back");
    }

    #[test]
    fn a_newer_database_is_not_touched() {
        let scratch = Scratch::new("newer");
        let path = scratch.0.join("notes.db");
        drop(Database::open(&path, &[V1, V2]).unwrap());
        assert!(matches!(Database::open(&path, &[V1]), Err(Error::Newer { found: 2, known: 1 })));
        assert_eq!(Database::open(&path, &[V1, V2]).unwrap().format().unwrap(), 2);
    }

    #[test]
    fn a_backup_replaces_an_older_one() {
        let scratch = Scratch::new("backup");
        let database = Database::open(&scratch.0.join("a.db"), &[V1]).unwrap();
        let copy = scratch.0.join("copy.db");
        database.back_up(&copy).unwrap();
        database.connection().execute("INSERT INTO notes (body) VALUES ('later')", []).unwrap();
        database.back_up(&copy).unwrap();
        assert_eq!(bodies(&Database::open(&copy, &[V1]).unwrap()), ["later"]);
    }

    #[test]
    fn full_text_search_is_built_in() {
        let scratch = Scratch::new("fts");
        let database = Database::open(&scratch.0.join("f.db"), &["CREATE VIRTUAL TABLE s USING fts5(body);"]).unwrap();
        database.connection().execute("INSERT INTO s VALUES ('Привет, мир')", []).unwrap();
        let found: i64 = database.connection().query_row("SELECT count(*) FROM s WHERE s MATCH 'привет'", [], |row| row.get(0)).unwrap();
        assert_eq!(found, 1);
    }
}
