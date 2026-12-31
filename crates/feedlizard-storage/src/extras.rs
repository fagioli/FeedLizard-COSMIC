use super::*;

impl Library {
    pub fn last_row(&self) -> i64 {
        self.connection
            .query_row("SELECT COALESCE(max(rowid),0) FROM articles", [], |r| {
                r.get(0)
            })
            .unwrap_or(i64::MAX)
    }
    pub fn new_headlines(&self, after: i64) -> Vec<(String, String)> {
        let Ok(mut stmt)=self.connection.prepare("SELECT feed_stable_id,title FROM articles WHERE rowid>? AND is_read=0 ORDER BY rowid DESC LIMIT 2000") else{return vec![]};
        let Ok(rows) = stmt.query_map([after], |r| Ok((r.get(0)?, r.get(1)?))) else {
            return vec![];
        };
        rows.flatten().collect()
    }

    pub fn favorite(&self, id: &str, on: bool, notify: bool) -> Result<(), StorageError> {
        self.connection
            .execute(
                "UPDATE feeds SET favorite=?2,notify=?3 WHERE stable_id=?1 AND archived=0",
                params![id, on, notify],
            )
            .map_err(sqlite)?;
        Ok(())
    }
    pub fn unsubscribe_preserving_saved(&mut self, id: &str) -> Result<(), StorageError> {
        let tx = self.connection.transaction().map_err(sqlite)?;
        let drop_rows = "SELECT rowid FROM articles WHERE feed_stable_id=?1 AND is_starred=0 AND stable_id NOT IN (SELECT article_id FROM read_later)";
        for table in ["article_fts", "articles"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE rowid IN ({drop_rows})"),
                [id],
            )
            .map_err(sqlite)?;
        }
        tx.execute("UPDATE feeds SET archived=1, favorite=0,notify=0,folder_id=NULL,etag=NULL,last_modified=NULL WHERE stable_id=?1",[id]).map_err(sqlite)?;
        tx.execute("DELETE FROM feeds WHERE stable_id=?1 AND NOT EXISTS(SELECT 1 FROM articles WHERE feed_stable_id=?1)",[id]).map_err(sqlite)?;
        tx.commit().map_err(sqlite)
    }

    // Undo records live only on the worker connection, never in backups.
    pub fn begin_undo(&self) -> Result<i64, StorageError> {
        self.connection.execute_batch("CREATE TEMP TABLE IF NOT EXISTS undo_items(seq INTEGER PRIMARY KEY AUTOINCREMENT);
            CREATE TEMP TABLE IF NOT EXISTS undo_reads(seq INTEGER,article TEXT,stamp INTEGER);
            CREATE TEMP TABLE IF NOT EXISTS undo_saved(seq INTEGER,article TEXT,body BLOB);
            INSERT INTO undo_items DEFAULT VALUES;
            DELETE FROM undo_items WHERE seq <= (SELECT max(seq)-4 FROM undo_items);
            DELETE FROM undo_reads WHERE seq NOT IN (SELECT seq FROM undo_items);
            DELETE FROM undo_saved WHERE seq NOT IN (SELECT seq FROM undo_items);
            CREATE TEMP TRIGGER capture_read AFTER UPDATE OF is_read ON main.articles
              WHEN old.is_read=0 AND new.is_read=1 BEGIN
              INSERT INTO undo_reads SELECT max(seq),new.stable_id,new.modified_at FROM undo_items; END;
            CREATE TEMP TRIGGER capture_saved BEFORE DELETE ON main.read_later BEGIN
              INSERT INTO undo_saved SELECT max(seq),old.article_id,old.document FROM undo_items; END;").map_err(sqlite)?;
        self.connection
            .query_row("SELECT max(seq) FROM undo_items", [], |r| r.get(0))
            .map_err(sqlite)
    }
    pub fn finish_undo(&self, seq: i64) -> Result<bool, StorageError> {
        self.connection
            .execute_batch("DROP TRIGGER temp.capture_read;DROP TRIGGER temp.capture_saved;")
            .map_err(sqlite)?;
        // Capture the field clock after the persistent timestamp trigger runs.
        self.connection.execute("UPDATE undo_reads SET stamp=(SELECT read_ms FROM articles WHERE stable_id=article) WHERE seq=?1",[seq]).map_err(sqlite)?;
        self.connection.query_row("SELECT EXISTS(SELECT 1 FROM undo_reads WHERE seq=?1) OR EXISTS(SELECT 1 FROM undo_saved WHERE seq=?1)",[seq],|r|r.get(0)).map_err(sqlite)
    }
    pub fn undo(&mut self, seq: i64, now: i64) -> Result<(), StorageError> {
        let tx = self.connection.transaction().map_err(sqlite)?;
        tx.execute("UPDATE articles SET is_read=0,modified_at=?2 WHERE is_read=1 AND (stable_id,read_ms) IN (SELECT article,stamp FROM undo_reads WHERE seq=?1)",params![seq,now]).map_err(sqlite)?;
        tx.execute("INSERT OR IGNORE INTO read_later(article_id,document) SELECT article,body FROM undo_saved WHERE seq=?1 AND article IN (SELECT stable_id FROM articles) AND NOT EXISTS(SELECT 1 FROM undo_saved s WHERE s.article=undo_saved.article AND s.seq>?1)",[seq]).map_err(sqlite)?;
        tx.execute("DELETE FROM undo_reads WHERE seq=?1", [seq])
            .map_err(sqlite)?;
        tx.execute("DELETE FROM undo_saved WHERE seq=?1", [seq])
            .map_err(sqlite)?;
        tx.commit().map_err(sqlite)
    }
    // Leave one early retry for a connection change, then back off to
    // at most one request per day for consistently unavailable pages.
    pub fn failed_download(&self, generation: i64, now: i64) -> Result<(), StorageError> {
        self.connection.execute("UPDATE read_later SET retry_after=?2+CASE WHEN failed_attempts=0 THEN 0 ELSE min(86400,180 << min(failed_attempts,9)) END,
        failed_attempts=min(10,failed_attempts+1) WHERE id=?1 AND document IS NULL",params![generation,now]).map_err(sqlite)?;
        Ok(())
    }
    pub fn offline_queue(
        &self,
        after: i64,
        now: i64,
    ) -> Result<Vec<(i64, String, String)>, StorageError> {
        let mut stmt=self.connection.prepare("SELECT r.id,r.article_id,a.url FROM read_later r JOIN articles a ON a.stable_id=r.article_id WHERE r.document IS NULL AND a.url IS NOT NULL AND r.retry_after<=?2 ORDER BY r.id<=?1,r.id LIMIT 4").map_err(sqlite)?;
        stmt.query_map([after, now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(sqlite)?
            .collect::<Result<_, _>>()
            .map_err(sqlite)
    }
    /// Opening an already-read story counts. Merely selecting a row never does.
    pub fn record_visit(&mut self, id: &str, session: &str) -> Result<(), StorageError> {
        let tx = self.connection.transaction().map_err(sqlite)?;
        tx.execute("INSERT OR REPLACE INTO reading_history(article_id) SELECT stable_id FROM articles WHERE stable_id=?1",[id]).map_err(sqlite)?;
        tx.execute("DELETE FROM reading_history WHERE seq <= (SELECT seq FROM reading_history ORDER BY seq DESC LIMIT 1 OFFSET 500)",[]).map_err(sqlite)?;
        tx.execute(
            "INSERT OR REPLACE INTO reader_settings(key,value) VALUES ('session',?1)",
            [session],
        )
        .map_err(sqlite)?;
        tx.commit().map_err(sqlite)
    }
    pub fn clear_history(&mut self) -> Result<(), StorageError> {
        let tx = self.connection.transaction().map_err(sqlite)?;
        tx.execute_batch(
            "DELETE FROM reading_history; DELETE FROM reader_settings WHERE key='session';",
        )
        .map_err(sqlite)?;
        tx.commit().map_err(sqlite)
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.connection
            .query_row(
                "SELECT value FROM reader_settings WHERE key=?1",
                [key],
                |r| r.get(0),
            )
            .optional()
            .map_err(sqlite)
    }
    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.connection
            .execute(
                "INSERT OR REPLACE INTO reader_settings(key,value) VALUES (?1,?2)",
                params![key, value],
            )
            .map_err(sqlite)?;
        Ok(())
    }
    pub fn snapshot(&self, path: &Path, preferences: &str) -> Result<(), StorageError> {
        if path.try_exists().unwrap_or(true) {
            return Err(StorageError::InvalidInput("choose a new backup filename"));
        }
        let temp = tempfile::tempdir().map_err(|e| StorageError::ImportExport(e.to_string()))?;
        let file = temp.path().join("snapshot");
        // SQLite VACUUM can renumber articles.rowid. Use the backup API to preserve FTS row identities.
        self.connection
            .backup(
                rusqlite::MAIN_DB,
                &file,
                None::<fn(rusqlite::backup::Progress)>,
            )
            .map_err(sqlite)?;
        {
            let copy = Self::open(&file)?;
            copy.set_setting("preferences", preferences)?;
            copy.integrity_check()?;
            copy.connection
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .map_err(sqlite)?;
        }
        super::backup::export_new(path, &file)
            .map_err(|e| StorageError::ImportExport(e.to_string()))
    }
}
