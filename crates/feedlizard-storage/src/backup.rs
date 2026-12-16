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

fn atomic_export(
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
