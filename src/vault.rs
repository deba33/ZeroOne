//! The encrypted database file on disk: where it lives, first-time setup
//! (including moving in the plain database of older versions) and unlocking.
//!
//! [`create`] and [`open`] run Argon2 and take about half a second on purpose;
//! call them off the UI thread.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

use crate::crypto::{self, CryptoError, KdfParams, SecretKey, VAULT_MAGIC, atomic_write};
use crate::db::Db;

const VAULT_FILE: &str = "zeroone.vault";
/// Plain SQLite file written by versions before encryption.
const LEGACY_FILE: &str = "zeroone.db";
const SQLITE_HEADER: &[u8] = b"SQLite format 3\0";

pub fn data_dir() -> PathBuf {
    directories::ProjectDirs::from("", "", "ZeroOne")
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Startup {
    /// No encrypted database yet: the user must create a password. `legacy`
    /// means an older plain database exists and will be encrypted.
    Setup { legacy: bool },
    /// An encrypted database exists: ask for the password.
    Locked,
}

pub fn startup_state() -> Startup {
    startup_state_in(&data_dir())
}

fn startup_state_in(dir: &Path) -> Startup {
    if dir.join(VAULT_FILE).exists() {
        Startup::Locked
    } else {
        Startup::Setup { legacy: dir.join(LEGACY_FILE).exists() }
    }
}

#[derive(Debug)]
pub enum UnlockError {
    WrongPassword,
    Other(String),
}

impl std::fmt::Display for UnlockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UnlockError::WrongPassword => f.write_str("Wrong password. Try again."),
            UnlockError::Other(e) => f.write_str(e),
        }
    }
}

/// Decrypt the database. Slow on purpose (Argon2).
pub fn open(password: &str) -> Result<Db, UnlockError> {
    open_in(&data_dir(), password)
}

fn open_in(dir: &Path, password: &str) -> Result<Db, UnlockError> {
    let path = dir.join(VAULT_FILE);
    let data = std::fs::read(&path).map_err(|e| UnlockError::Other(format!("Can't read {}: {e}", path.display())))?;
    let (image, key) = crypto::open(password, VAULT_MAGIC, &data).map_err(|e| match e {
        CryptoError::WrongPassword => UnlockError::WrongPassword,
        other => UnlockError::Other(other.to_string()),
    })?;
    let mut db = Db::from_bytes(&image).map_err(|e| UnlockError::Other(format!("{e:#}")))?;
    // Saving right away also stores any schema upgrade done while loading.
    db.attach_vault(path, key).map_err(|e| UnlockError::Other(format!("{e:#}")))?;
    Ok(db)
}

/// First run: create the encrypted database with `password`, moving in the
/// data of an older plain database if there is one. Slow on purpose (Argon2).
pub fn create(password: &str) -> Result<Db> {
    create_in(&data_dir(), password, KdfParams::DEFAULT)
}

fn create_in(dir: &Path, password: &str, params: KdfParams) -> Result<Db> {
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let vault = dir.join(VAULT_FILE);
    if vault.exists() {
        bail!("An encrypted database already exists.");
    }
    let legacy = dir.join(LEGACY_FILE);
    let had_legacy = legacy.exists();
    let mut db = if had_legacy { Db::load_plain_file(&legacy)? } else { Db::in_memory()? };

    let key = SecretKey::generate(password, params)?;
    db.attach_vault(vault.clone(), key.clone())?;

    // Make sure the new file really decrypts before removing any plain data.
    let written = std::fs::read(&vault)?;
    let image = key.unseal(VAULT_MAGIC, &written).context("verify the encrypted database")?;
    Db::from_bytes(&image).context("verify the encrypted database")?;

    if had_legacy {
        // The data is safely encrypted now. If the plain copy can't be removed
        // (e.g. another program holds it), don't fail setup: Settings offers
        // to delete it later.
        if let Err(e) = remove_legacy_in(dir) {
            eprintln!("{e:#}");
        }
        if let Err(e) = encrypt_old_backups(dir, &key) {
            eprintln!("encrypt old backups: {e:#}");
        }
    }
    Ok(db)
}

/// Plain database files written by versions before encryption.
const LEGACY_FILES: [&str; 3] = [LEGACY_FILE, "zeroone.db-wal", "zeroone.db-shm"];

/// Plain files from older versions still lying next to the encrypted
/// database (only reported once the encrypted one exists).
pub fn legacy_leftovers() -> Vec<PathBuf> {
    legacy_leftovers_in(&data_dir())
}

fn legacy_leftovers_in(dir: &Path) -> Vec<PathBuf> {
    if !dir.join(VAULT_FILE).exists() {
        return vec![];
    }
    LEGACY_FILES.iter().map(|n| dir.join(n)).filter(|p| p.exists()).collect()
}

/// Delete the plain files, retrying a few times: antivirus or the search
/// indexer may hold them for a moment. Blocks for up to ~3 s; call it off the
/// UI thread. Refuses while there is no encrypted database.
pub fn remove_legacy() -> Result<()> {
    remove_legacy_in(&data_dir())
}

fn remove_legacy_in(dir: &Path) -> Result<()> {
    if !dir.join(VAULT_FILE).exists() {
        bail!("No encrypted database yet; keeping the old one.");
    }
    let mut failed = None;
    for attempt in 1..=5u64 {
        failed = None;
        for p in legacy_leftovers_in(dir) {
            if let Err(e) = std::fs::remove_file(&p) {
                failed = Some(anyhow::anyhow!("Can't delete {}: {e}", p.display()));
            }
        }
        if failed.is_none() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(200 * attempt));
    }
    Err(failed.unwrap_or_else(|| anyhow::anyhow!("Can't delete the old database")))
}

/// Older versions saved plain `zeroone.<timestamp>.bak` copies before a
/// "Replace all" import. Encrypt them in place (`….vault.bak`) so no plain
/// copy of the data is left behind, without losing them.
fn encrypt_old_backups(dir: &Path, key: &SecretKey) -> Result<usize> {
    let mut done = 0;
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if !(name.starts_with("zeroone.") && name.ends_with(".bak")) || name.ends_with(".vault.bak") {
            continue;
        }
        let bytes = zeroize::Zeroizing::new(std::fs::read(&path)?);
        if !bytes.starts_with(SQLITE_HEADER) {
            continue;
        }
        atomic_write(&path.with_extension("vault.bak"), &key.seal(VAULT_MAGIC, &bytes)?)?;
        std::fs::remove_file(&path)?;
        done += 1;
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Todo, today};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("zeroone-test-{tag}-{}", crate::model::new_id()));
            std::fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn fresh_setup_then_unlock() {
        let dir = TempDir::new("fresh");
        assert_eq!(startup_state_in(&dir.0), Startup::Setup { legacy: false });
        let db = create_in(&dir.0, "pw-12345", KdfParams::TEST).unwrap();
        db.upsert_todo(&Todo::new("secret plan", today())).unwrap();
        drop(db);
        assert_eq!(startup_state_in(&dir.0), Startup::Locked);

        // the file on disk doesn't contain the data in the clear
        let raw = std::fs::read(dir.0.join(VAULT_FILE)).unwrap();
        assert!(!raw.windows(11).any(|w| w == b"secret plan"));

        assert!(matches!(open_in(&dir.0, "wrong-pass"), Err(UnlockError::WrongPassword)));
        let db = open_in(&dir.0, "pw-12345").unwrap();
        assert_eq!(db.list_todos().unwrap()[0].title, "secret plan");
        assert!(create_in(&dir.0, "again-123", KdfParams::TEST).is_err());
    }

    #[test]
    fn migrates_plain_database_and_old_backups() {
        let dir = TempDir::new("legacy");
        let plain = Db::in_memory().unwrap();
        plain.upsert_todo(&Todo::new("from v1", today())).unwrap();
        let image = plain.to_bytes().unwrap();
        std::fs::write(dir.0.join(LEGACY_FILE), &image).unwrap();
        std::fs::write(dir.0.join("zeroone.20261130-120000.bak"), &image).unwrap();
        // Older versions ran the file in WAL mode; an in-memory copy can't be
        // opened as WAL unless that's handled (this broke real migrations).
        {
            let conn = rusqlite::Connection::open(dir.0.join(LEGACY_FILE)).unwrap();
            let mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0)).unwrap();
            assert_eq!(mode, "wal");
        }
        assert_eq!(startup_state_in(&dir.0), Startup::Setup { legacy: true });

        let db = create_in(&dir.0, "pw-12345", KdfParams::TEST).unwrap();
        assert_eq!(db.list_todos().unwrap()[0].title, "from v1");
        assert!(!dir.0.join(LEGACY_FILE).exists());
        assert!(!dir.0.join("zeroone.20261130-120000.bak").exists());
        let bak = std::fs::read(dir.0.join("zeroone.20261130-120000.vault.bak")).unwrap();
        assert!(crypto::is_sealed(VAULT_MAGIC, &bak));
        assert_eq!(startup_state_in(&dir.0), Startup::Locked);
    }

    #[test]
    fn leftover_plain_files_are_found_and_removed() {
        let dir = TempDir::new("leftover");
        std::fs::write(dir.0.join(LEGACY_FILE), b"plain").unwrap();
        // without an encrypted database nothing is touched
        assert!(legacy_leftovers_in(&dir.0).is_empty());
        assert!(remove_legacy_in(&dir.0).is_err());
        assert!(dir.0.join(LEGACY_FILE).exists());

        std::fs::write(dir.0.join(VAULT_FILE), b"sealed").unwrap();
        std::fs::write(dir.0.join("zeroone.db-wal"), b"wal").unwrap();
        assert_eq!(legacy_leftovers_in(&dir.0).len(), 2);
        remove_legacy_in(&dir.0).unwrap();
        assert!(legacy_leftovers_in(&dir.0).is_empty());
        assert!(dir.0.join(VAULT_FILE).exists());
    }

    #[test]
    fn password_change_reencrypts() {
        let dir = TempDir::new("change");
        let mut db = create_in(&dir.0, "old-pass1", KdfParams::TEST).unwrap();
        db.set_key(SecretKey::generate("new-pass1", KdfParams::TEST).unwrap()).unwrap();
        drop(db);
        assert!(matches!(open_in(&dir.0, "old-pass1"), Err(UnlockError::WrongPassword)));
        assert!(open_in(&dir.0, "new-pass1").is_ok());
    }
}
