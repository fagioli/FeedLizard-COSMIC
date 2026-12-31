use crate::{Library, StorageError};
use std::{io::Write, path::Path};

impl Library {
    /// Serialize and validate the whole backup before touching the destination.
    pub fn export_backup(&self, path: impl AsRef<Path>) -> Result<(), StorageError> {
        let output = self.subscription_backup()?;
        atomic_export(path.as_ref(), |file| file.write_all(output.as_bytes()))
            .map_err(|error| StorageError::ImportExport(format!("Could not export OPML. {error}")))
    }
}

pub(super) fn atomic_export(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let directory = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(directory)?;
    write(staged.as_file_mut())?;
    staged.as_file().sync_all()?;
    // Never fall back to truncating the user's existing backup if the
    // filesystem or document portal cannot replace the file atomically.
    staged.persist(path).map_err(|e| e.error)?;
    Ok(())
}

// A document portal may grant access only to the chosen filename. Always
// create a *new* private file, even if a different file appears during export.
pub(super) fn export_new(path: &Path, source: &Path) -> std::io::Result<()> {
    use std::fs::{File, OpenOptions};
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut input = File::open(source)?;
    match tempfile::NamedTempFile::new_in(parent) {
        Ok(mut temp) => {
            std::io::copy(&mut input, temp.as_file_mut())?;
            temp.as_file().sync_all()?;
            temp.persist_noclobber(path).map_err(|e| e.error)?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let mut options = OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut output = options.open(path)?;
            std::io::copy(&mut input, &mut output)?;
            output.sync_all()?;
        }
        Err(e) => return Err(e),
    }
    Ok(())
}

// The caller holds the write reservation. A second read-only connection
// sees the last committed state including WAL pages. Never migrate the copy.
pub(super) fn before_upgrade(path: &Path, version: i64) -> Result<(), Box<dyn std::error::Error>> {
    use rusqlite::{Connection, OpenFlags};
    let dir = path.parent().unwrap_or(Path::new("."));
    let stage = tempfile::Builder::new()
        .prefix(".upgrade-")
        .tempfile_in(dir)?;
    let source = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    source.backup(
        rusqlite::MAIN_DB,
        stage.path(),
        None::<fn(rusqlite::backup::Progress)>,
    )?;
    {
        let check = Connection::open(stage.path())?;
        let mode: String = check.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
        let valid: String = check.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        let schema: i64 = check.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if valid != "ok" || schema != version || mode != "delete" {
            return Err("Library copy could not be verified".into());
        }
    }
    stage.as_file().sync_all()?;
    let filename = format!(
        "{}.pre-v{version}-{}.sqlite3",
        path.file_name().unwrap_or_default().to_string_lossy(),
        stage
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .trim_start_matches(".upgrade-")
    );
    stage.persist_noclobber(dir.join(filename))?;
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_export_preserves_existing_file_and_cleans_up() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("backup.opml");
        std::fs::write(&path, b"previous").unwrap();
        let result = atomic_export(&path, |f| {
            f.write_all(b"partial")?;
            Err(std::io::Error::other("injected failure"))
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"previous");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
        atomic_export(&path, |f| f.write_all(b"new")).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert!(
            atomic_export(directory.path(), |f| f
                .write_all(b"cannot rename over directory"))
            .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
    }
}
