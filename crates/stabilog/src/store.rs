//! stabiLog's own history, in a SQLite file in the user's data folder
//! (`~/.local/share/stabilog/stabilog.db`, readable only by them). It keeps
//! events after the system's logs have been rotated away.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use stabilog_core::{Boot, Event, Kind, Ts};

pub struct Store {
    db: Connection,
}

/// Where the history lives: `$XDG_DATA_HOME/stabilog`, else
/// `~/.local/share/stabilog`.
pub fn default_path() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or("HOME isn't set, so there's nowhere to keep the history.")?;
    Ok(base.join("stabilog").join("stabilog.db"))
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
    key     TEXT PRIMARY KEY,
    at      INTEGER NOT NULL,
    kind    TEXT NOT NULL,
    subject TEXT NOT NULL,
    old     TEXT,
    new     TEXT,
    package TEXT,
    detail  TEXT NOT NULL,
    boot    TEXT
);
CREATE INDEX IF NOT EXISTS events_at ON events (at);
CREATE TABLE IF NOT EXISTS boots (
    id     TEXT PRIMARY KEY,
    first  INTEGER NOT NULL,
    last   INTEGER NOT NULL,
    kernel TEXT,
    clean  INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS state (
    name  TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
";

impl Store {
    pub fn open(path: &Path) -> Result<Store, String> {
        if let Some(dir) = path.parent() {
            create_private_dir(dir)?;
        }
        let db = Connection::open(path)
            .map_err(|e| format!("could not open {}: {e}", path.display()))?;
        restrict(path)?;
        db.busy_timeout(std::time::Duration::from_secs(10))
            .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA journal_mode = WAL;")
            .map_err(|e| e.to_string())?;
        db.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
        Ok(Store { db })
    }

    /// A store that lives only in memory, for tests.
    #[cfg(test)]
    pub fn in_memory() -> Store {
        let db = Connection::open_in_memory().expect("an in-memory database");
        db.execute_batch(SCHEMA).expect("the schema");
        Store { db }
    }

    /// Stores events, ignoring ones already stored; returns the new ones.
    pub fn add_events(&mut self, events: &[Event]) -> Result<Vec<Event>, String> {
        let tx = self.db.transaction().map_err(|e| e.to_string())?;
        let mut added = Vec::new();
        {
            let mut insert = tx
                .prepare_cached(
                    "INSERT OR IGNORE INTO events (key, at, kind, subject, old, new, package, detail, boot)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )
                .map_err(|e| e.to_string())?;
            for e in events {
                let n = insert
                    .execute(params![
                        e.key,
                        e.at,
                        e.kind.name(),
                        e.subject,
                        e.old,
                        e.new,
                        e.package,
                        e.detail,
                        e.boot
                    ])
                    .map_err(|e| e.to_string())?;
                if n == 1 {
                    added.push(e.clone());
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(added)
    }

    pub fn set_package(&mut self, key: &str, package: &str) -> Result<(), String> {
        self.db
            .execute(
                "UPDATE events SET package = ?2 WHERE key = ?1",
                params![key, package],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn events(&self) -> Result<Vec<Event>, String> {
        let mut q = self
            .db
            .prepare("SELECT key, at, kind, subject, old, new, package, detail, boot FROM events ORDER BY at, key")
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(2)?,
                    Event {
                        key: r.get(0)?,
                        at: r.get(1)?,
                        kind: Kind::Slept, // set below
                        subject: r.get(3)?,
                        old: r.get(4)?,
                        new: r.get(5)?,
                        package: r.get(6)?,
                        detail: r.get(7)?,
                        boot: r.get(8)?,
                    },
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            let (kind, mut event) = row.map_err(|e| e.to_string())?;
            // Kinds a newer version added are skipped by an older one.
            if let Some(kind) = Kind::parse(&kind) {
                event.kind = kind;
                out.push(event);
            }
        }
        Ok(out)
    }

    /// Records a boot, widening what's known of it.
    pub fn add_boot(&mut self, id: &str, first: Ts, last: Ts) -> Result<(), String> {
        self.db
            .execute(
                "INSERT INTO boots (id, first, last) VALUES (?1, ?2, ?3)
                 ON CONFLICT (id) DO UPDATE SET first = min(first, ?2), last = max(last, ?3)",
                params![id, first, last],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn set_kernel(&mut self, id: &str, kernel: &str, at: Ts) -> Result<(), String> {
        self.add_boot(id, at, at)?;
        self.db
            .execute(
                "UPDATE boots SET kernel = ?2 WHERE id = ?1",
                params![id, kernel],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn mark_clean(&mut self, id: &str, at: Ts) -> Result<(), String> {
        self.add_boot(id, at, at)?;
        self.db
            .execute("UPDATE boots SET clean = 1 WHERE id = ?1", params![id])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The boots, oldest first. `current` is the running boot's ID.
    pub fn boots(&self, current: Option<&str>) -> Result<Vec<Boot>, String> {
        let mut q = self
            .db
            .prepare("SELECT id, first, last, kernel, clean FROM boots ORDER BY first")
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map([], |r| {
                let id: String = r.get(0)?;
                Ok(Boot {
                    current: current == Some(id.as_str()),
                    id,
                    first: r.get(1)?,
                    last: r.get(2)?,
                    kernel: r.get(3)?,
                    clean: r.get::<_, i64>(4)? != 0,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }

    pub fn get(&self, name: &str) -> Option<String> {
        self.db
            .query_row("SELECT value FROM state WHERE name = ?1", [name], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten()
    }

    pub fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        self.db
            .execute(
                "INSERT INTO state (name, value) VALUES (?1, ?2)
                 ON CONFLICT (name) DO UPDATE SET value = ?2",
                params![name, value],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

fn create_private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("could not create {}: {e}", dir.display()))
}

/// The history says what crashed and what's installed: only its owner may
/// read it.
fn restrict(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("could not make {} private: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_stored_once_and_read_back() {
        let mut store = Store::in_memory();
        let mut e = Event::new("k1".into(), 10, Kind::Upgraded, "foo");
        e.old = Some("1".into());
        e.new = Some("2".into());
        assert_eq!(store.add_events(&[e.clone()]).unwrap().len(), 1);
        assert_eq!(store.add_events(&[e.clone()]).unwrap().len(), 0);
        store.set_package("k1", "foo").unwrap();
        let back = store.events().unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(
            (
                back[0].kind,
                back[0].package.as_deref(),
                back[0].new.as_deref()
            ),
            (Kind::Upgraded, Some("foo"), Some("2"))
        );
    }

    #[test]
    fn boots_widen_and_remember_kernel_and_shutdown() {
        let mut store = Store::in_memory();
        store.add_boot("b", 100, 200).unwrap();
        store.add_boot("b", 50, 150).unwrap();
        store.set_kernel("b", "7.0", 120).unwrap();
        store.mark_clean("b", 300).unwrap();
        let boots = store.boots(Some("b")).unwrap();
        assert_eq!(
            boots[0],
            Boot {
                id: "b".into(),
                first: 50,
                last: 300,
                kernel: Some("7.0".into()),
                clean: true,
                current: true
            }
        );
    }

    #[test]
    fn the_database_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("stabilog-test-{}", std::process::id()));
        let path = dir.join("sub").join("t.db");
        let mut store = Store::open(&path).unwrap();
        store.set("a", "1").unwrap();
        assert_eq!(store.get("a").as_deref(), Some("1"));
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
