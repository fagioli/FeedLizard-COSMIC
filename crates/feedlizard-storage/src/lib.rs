mod backup;
mod error;
mod extras;
mod filters;
mod models;
mod reading_sync;
pub use filters::{ArticleFilter, SmartFolder};
mod schema;

pub use error::StorageError;
pub use models::*;
pub use schema::SCHEMA_VERSION;

use error::sqlite;
use feedlizard_core::{
    domain::RETENTION_SECONDS,
    identity::{feed_id, normalize_url},
    ingestion,
    opml::{self, OpmlFeed, OpmlLibrary},
    parser::{self, FeedFormat, ImageSource},
};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Row, Transaction, params, params_from_iter,
    types::Value,
};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

// Keep the editor and storage validation aligned with SQLite length(TEXT).
pub const MAX_FOLDER_NAME_CHARS: usize = 500;
pub const MAX_FEED_NAME_CHARS: usize = 1000;

pub struct Library {
    connection: Connection,
}

enum DuplicatePolicy {
    UpdateFromFile,
    KeepLocal,
}

enum IngestMode {
    Upsert,
    RefreshOnly,
}

impl Library {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let mut connection =
            Connection::open(path).map_err(|error| StorageError::Open(error.to_string()))?;
        schema::configure(&connection)?;
        schema::migrate(&mut connection)?;
        Ok(Self { connection })
    }

    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|error| StorageError::Open(error.to_string()))?;
        connection
            .busy_timeout(std::time::Duration::from_secs(2))
            .map_err(sqlite)?;
        Ok(Self { connection })
    }

    pub fn schema_version(&self) -> Result<i64, StorageError> {
        self.connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(sqlite)
    }

    pub fn create_folder(
        &mut self,
        name: &str,
        parent_id: Option<i64>,
        now: i64,
    ) -> Result<FolderRecord, StorageError> {
        let name = checked_name(name, "folder name", MAX_FOLDER_NAME_CHARS)?;
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sqlite)?;
        let folder = ensure_folder(&transaction, name, parent_id, now)?;
        transaction.commit().map_err(sqlite)?;
        Ok(folder)
    }

    pub fn rename_folder(&mut self, id: i64, name: &str, now: i64) -> Result<(), StorageError> {
        let name = checked_name(name, "folder name", MAX_FOLDER_NAME_CHARS)?;
        // SQLite UNIQUE(parent_id, name) permits duplicate roots (NULL parents).
        // OPML identifies sibling folders by name, so they would merge on restore.
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sqlite)?;
        let duplicate: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM folders f JOIN folders sibling ON sibling.parent_id IS f.parent_id
             WHERE f.id=?1 AND sibling.id<>f.id AND sibling.name=?2 COLLATE NOCASE)",
            params![id, name], |row| row.get(0)).map_err(sqlite)?;
        if duplicate {
            return Err(StorageError::Constraint(
                "A folder with that name already exists here.".into(),
            ));
        }
        let changed = transaction
            .execute(
                "UPDATE folders SET name=?1, modified_at=?2 WHERE id=?3",
                params![name, now, id],
            )
            .map_err(sqlite)?;
        if changed == 0 {
            return Err(StorageError::NotFound("folder"));
        }
        transaction.commit().map_err(sqlite)
    }

    pub fn delete_folder(&mut self, id: i64) -> Result<(), StorageError> {
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sqlite)?;
        let conflict: Option<String> = transaction.query_row(
            "SELECT child.name FROM folders child JOIN folders root ON root.name=child.name COLLATE NOCASE
             WHERE child.parent_id=?1 AND root.parent_id IS NULL AND root.id<>?1 LIMIT 1",
            [id], |row| row.get(0)).optional().map_err(sqlite)?;
        if let Some(name) = conflict {
            return Err(StorageError::Constraint(format!(
                "Rename the subfolder “{name}” first. A top-level folder already has that name."
            )));
        }
        transaction
            .execute("UPDATE folders SET parent_id=NULL WHERE parent_id=?1", [id])
            .map_err(sqlite)?;
        let changed = transaction
            .execute("DELETE FROM folders WHERE id=?1", [id])
            .map_err(sqlite)?;
        if changed == 0 {
            return Err(StorageError::NotFound("folder"));
        }
        transaction.commit().map_err(sqlite)
    }

    pub fn list_folders(&self) -> Result<Vec<FolderRecord>, StorageError> {
        let mut statement = self.connection.prepare("SELECT id, stable_id, name, parent_id, sort_order FROM folders ORDER BY parent_id, sort_order, name COLLATE NOCASE, id").map_err(sqlite)?;
        statement
            .query_map([], map_folder)
            .map_err(sqlite)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sqlite)
    }

    pub fn add_subscription(
        &mut self,
        feed_url: &str,
        title: &str,
        format: FeedFormat,
        site_url: Option<&str>,
        now: i64,
    ) -> Result<String, StorageError> {
        let normalized = normalize_url(feed_url);
        validate_web_url(&normalized)?;
        let stable_id = feed_id(&normalized);
        let title = checked_name(title, "feed title", MAX_FEED_NAME_CHARS)?;
        if self.connection.execute("UPDATE feeds SET archived=0,fetch_url=?2,modified_at=?3 WHERE stable_id=?1 AND archived=1",params![stable_id,feed_url,now]).map_err(sqlite)?==1{return Ok(stable_id)}
        self.connection.execute(
            "INSERT INTO feeds(stable_id, normalized_url, fetch_url, site_url, display_name, publisher_name, format, created_at, modified_at) VALUES(?1,?2,?3,?4,?5,?5,?6,?7,?7)",
            params![stable_id, normalized, feed_url, site_url, title, format_string(format), now],
        ).map_err(sqlite)?;
        Ok(stable_id)
    }

    pub fn remove_subscription(&mut self, stable_id: &str) -> Result<(), StorageError> {
        let transaction = self.connection.transaction().map_err(sqlite)?;
        transaction.execute("DELETE FROM article_fts WHERE rowid IN (SELECT rowid FROM articles WHERE feed_stable_id=?1)", [stable_id]).map_err(sqlite)?;
        let changed = transaction
            .execute("DELETE FROM feeds WHERE stable_id=?1", [stable_id])
            .map_err(sqlite)?;
        if changed == 0 {
            return Err(StorageError::NotFound("feed"));
        }
        transaction.commit().map_err(sqlite)
    }

    pub fn set_feed_custom_name(
        &mut self,
        stable_id: &str,
        custom_name: Option<&str>,
        now: i64,
    ) -> Result<(), StorageError> {
        let value = custom_name
            .map(|name| checked_name(name, "custom feed name", MAX_FEED_NAME_CHARS))
            .transpose()?;
        let transaction = self.connection.transaction().map_err(sqlite)?;
        let changed = transaction.execute("UPDATE feeds SET custom_name=?1, display_name=COALESCE(?1,publisher_name), modified_at=?2 WHERE stable_id=?3", params![value, now, stable_id]).map_err(sqlite)?;
        if changed == 0 {
            return Err(StorageError::NotFound("feed"));
        }
        refresh_feed_fts(&transaction, stable_id)?;
        transaction.commit().map_err(sqlite)
    }

    pub fn move_feed(
        &mut self,
        stable_id: &str,
        folder_id: Option<i64>,
        now: i64,
    ) -> Result<(), StorageError> {
        let changed = self
            .connection
            .execute(
                "UPDATE feeds SET folder_id=?1, modified_at=?2 WHERE stable_id=?3",
                params![folder_id, now, stable_id],
            )
            .map_err(sqlite)?;
        if changed == 0 {
            return Err(StorageError::NotFound("feed"));
        }
        Ok(())
    }

    pub fn list_feeds(&self) -> Result<Vec<FeedRecord>, StorageError> {
        let mut statement = self.connection.prepare("SELECT stable_id,normalized_url,fetch_url,effective_fetch_url,site_url,display_name,publisher_name,custom_name,format,folder_id,favicon_url,feed_image_url,etag,last_modified,last_refresh_attempt_at,last_refresh_at,last_http_status,consecutive_failures,last_refresh_status,favorite,notify FROM feeds WHERE archived=0 ORDER BY display_name COLLATE NOCASE,stable_id").map_err(sqlite)?;
        statement
            .query_map([], map_feed)
            .map_err(sqlite)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sqlite)
    }

    pub fn feed(&self, stable_id: &str) -> Result<FeedRecord, StorageError> {
        self.connection
            .query_row("SELECT stable_id,normalized_url,fetch_url,effective_fetch_url,site_url,display_name,publisher_name,custom_name,format,folder_id,favicon_url,feed_image_url,etag,last_modified,last_refresh_attempt_at,last_refresh_at,last_http_status,consecutive_failures,last_refresh_status,favorite,notify FROM feeds WHERE archived=0 AND stable_id=?1", [stable_id], map_feed)
            .optional()
            .map_err(sqlite)?
            .ok_or(StorageError::NotFound("feed"))
    }

    pub fn set_feed_favicon(
        &mut self,
        stable_id: &str,
        favicon_url: &str,
    ) -> Result<(), StorageError> {
        let changed = self
            .connection
            .execute(
                "UPDATE feeds SET favicon_url=?2, modified_at=strftime('%s','now') WHERE stable_id=?1",
                rusqlite::params![stable_id, favicon_url],
            )
            .map_err(sqlite)?;
        if changed == 0 {
            return Err(StorageError::Constraint("feed does not exist".into()));
        }
        Ok(())
    }

    pub fn record_refresh(
        &mut self,
        stable_id: &str,
        metadata: &RefreshMetadata,
    ) -> Result<(), StorageError> {
        let success = metadata.failure_category.is_none();
        let changed = self.connection.execute(
            "UPDATE feeds SET etag=COALESCE(?1,etag),last_modified=COALESCE(?2,last_modified),last_refresh_attempt_at=?3,last_refresh_at=CASE WHEN ?4 THEN COALESCE(?5,?3) ELSE last_refresh_at END,last_http_status=?6,consecutive_failures=CASE WHEN ?4 THEN 0 ELSE consecutive_failures+1 END,last_refresh_status=CASE WHEN ?4 THEN 'success' ELSE 'failure' END,last_refresh_error=?7,effective_fetch_url=COALESCE(?8,effective_fetch_url),modified_at=?3 WHERE stable_id=?9",
            params![metadata.etag, metadata.last_modified, metadata.attempted_at, success, metadata.succeeded_at, metadata.http_status.map(i64::from), metadata.failure_category, metadata.final_fetch_url, stable_id],
        ).map_err(sqlite)?;
        if changed == 0 {
            return Err(StorageError::NotFound("feed"));
        }
        Ok(())
    }

    pub fn ingest_document(
        &mut self,
        source_url: &str,
        document: &str,
        now: i64,
    ) -> Result<IngestStats, StorageError> {
        self.ingest_fetched_document(source_url, source_url, document, now, None)
    }

    pub fn ingest_fetched_document(
        &mut self,
        subscription_url: &str,
        content_base_url: &str,
        document: &str,
        now: i64,
        refresh: Option<&RefreshMetadata>,
    ) -> Result<IngestStats, StorageError> {
        self.store_document(
            subscription_url,
            content_base_url,
            document,
            now,
            refresh,
            IngestMode::Upsert,
        )
    }

    /// A refresh response can arrive after the user removed the subscription.
    /// In that case discard the response and return `StorageError::NotFound`.
    pub fn refresh_fetched_document(
        &mut self,
        subscription_url: &str,
        content_base_url: &str,
        document: &str,
        metadata: &RefreshMetadata,
    ) -> Result<IngestStats, StorageError> {
        self.store_document(
            subscription_url,
            content_base_url,
            document,
            metadata.attempted_at,
            Some(metadata),
            IngestMode::RefreshOnly,
        )
    }

    fn store_document(
        &mut self,
        subscription_url: &str,
        content_base_url: &str,
        document: &str,
        now: i64,
        refresh: Option<&RefreshMetadata>,
        mode: IngestMode,
    ) -> Result<IngestStats, StorageError> {
        let parsed = parser::parse_with_source(document, content_base_url)
            .map_err(|error| StorageError::ImportExport(error.to_string()))?;
        let stable_feed_id = feed_id(subscription_url);
        let existing = self.existing_article_ids(&stable_feed_id)?;
        let prepared = ingestion::prepare(parsed, subscription_url, &existing, now);
        // Hold the write lock from the existence check through the upsert.
        // Parsing stays outside the transaction so unsubscribe never waits on it.
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sqlite)?;
        let refresh_only = matches!(mode, IngestMode::RefreshOnly);
        if refresh_only
            && !transaction
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM feeds WHERE stable_id=?1 AND archived=0)",
                    [&prepared.stable_feed_id],
                    |row| row.get::<_, bool>(0),
                )
                .map_err(sqlite)?
        {
            return Err(StorageError::NotFound("feed"));
        }
        upsert_parsed_feed(&transaction, subscription_url, &prepared, now)?;
        let feed_name: String = transaction
            .query_row(
                "SELECT display_name FROM feeds WHERE stable_id=?1",
                [&prepared.stable_feed_id],
                |row| row.get(0),
            )
            .map_err(sqlite)?;
        let mut stats = IngestStats {
            duplicates_in_document: prepared.duplicates_suppressed,
            ..IngestStats::default()
        };
        let cutoff = now.saturating_sub(RETENTION_SECONDS);
        for incoming in &prepared.articles {
            let existed: bool = transaction
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM articles WHERE stable_id=?1)",
                    [&incoming.stable_id],
                    |row| row.get(0),
                )
                .map_err(sqlite)?;
            // Publishers may keep expired stories in every response. A regular
            // refresh may update an older saved story, but must not re-add it.
            if refresh_only && !existed && incoming.retention_timestamp < cutoff {
                continue;
            }
            upsert_article(&transaction, incoming, &prepared.stable_feed_id, now)?;
            update_fts(&transaction, &incoming.article.stable_id, &feed_name)?;
            if existed {
                stats.updated += 1;
            } else {
                stats.inserted += 1;
            }
        }
        // A replacement document owns both validators. Only record_refresh
        // (304 or failure) may retain a validator omitted by the server.
        if let Some(metadata) = refresh {
            transaction.execute("UPDATE feeds SET etag=?1,last_modified=?2,last_refresh_attempt_at=?3,last_refresh_at=COALESCE(?4,?3),last_http_status=?5,consecutive_failures=0,last_refresh_status='success',last_refresh_error=NULL,effective_fetch_url=COALESCE(?6,effective_fetch_url),modified_at=?3 WHERE stable_id=?7", params![metadata.etag,metadata.last_modified,metadata.attempted_at,metadata.succeeded_at,metadata.http_status.map(i64::from),metadata.final_fetch_url,prepared.stable_feed_id]).map_err(sqlite)?;
        } else {
            transaction.execute("UPDATE feeds SET last_refresh_at=?1,last_refresh_status='success',modified_at=?1 WHERE stable_id=?2", params![now, prepared.stable_feed_id]).map_err(sqlite)?;
        }
        transaction.commit().map_err(sqlite)?;
        Ok(stats)
    }

    pub fn mark_article_read(
        &self,
        stable_id: &str,
        read: bool,
        now: i64,
    ) -> Result<(), StorageError> {
        let changed = self
            .connection
            .execute(
                "UPDATE articles SET is_read=?1,modified_at=?2 WHERE stable_id=?3",
                params![read, now, stable_id],
            )
            .map_err(sqlite)?;
        if changed == 0 {
            return Err(StorageError::NotFound("article"));
        }
        Ok(())
    }

    pub fn set_article_starred(
        &self,
        stable_id: &str,
        starred: bool,
        now: i64,
    ) -> Result<(), StorageError> {
        let changed = self
            .connection
            .execute(
                "UPDATE articles SET is_starred=?1,modified_at=?2 WHERE stable_id=?3",
                params![starred, now, stable_id],
            )
            .map_err(sqlite)?;
        if changed == 0 {
            return Err(StorageError::NotFound("article"));
        }
        Ok(())
    }

    // Resolve toggles against the committed row, even when multiple UI actions
    // are queued behind a refresh. Explicit menu commands still set a value.
    pub fn toggle_article_read(&self, id: &str, now: i64) -> Result<bool, StorageError> {
        self.connection.query_row(
            "UPDATE articles SET is_read=NOT is_read,modified_at=?2 WHERE stable_id=?1 RETURNING is_read",
            params![id,now], |row| row.get(0)).optional().map_err(sqlite)?.ok_or(StorageError::NotFound("article"))
    }

    pub fn toggle_article_starred(&self, id: &str, now: i64) -> Result<bool, StorageError> {
        self.connection.query_row(
            "UPDATE articles SET is_starred=NOT is_starred,modified_at=?2 WHERE stable_id=?1 RETURNING is_starred",
            params![id,now], |row| row.get(0)).optional().map_err(sqlite)?.ok_or(StorageError::NotFound("article"))
    }

    pub fn unstar_all(&mut self, now: i64) -> Result<usize, StorageError> {
        let transaction = self.connection.transaction().map_err(sqlite)?;
        let changed = transaction
            .execute(
                "UPDATE articles SET is_starred=0,modified_at=?1 WHERE is_starred=1",
                [now],
            )
            .map_err(sqlite)?;
        transaction.commit().map_err(sqlite)?;
        Ok(changed)
    }

    pub fn mark_all_read(
        &mut self,
        scope: ArticleScope<'_>,
        now: i64,
    ) -> Result<usize, StorageError> {
        let transaction = self.connection.transaction().map_err(sqlite)?;
        let changed = match scope {
            ArticleScope::Filtered(filter) => {
                let mut values = vec![Value::Integer(now)];
                let sql=filter.selection(&mut values)?;
                transaction.execute(&format!("UPDATE articles SET is_read=1,modified_at=? WHERE is_read=0 AND rowid IN ({sql})"),params_from_iter(values))
            }
            ArticleScope::Library | ArticleScope::Unread => transaction.execute("UPDATE articles SET is_read=1,modified_at=?1 WHERE is_read=0", [now]),
            ArticleScope::Morning{start,end}=>transaction.execute("UPDATE articles SET is_read=1,modified_at=?1 WHERE is_read=0 AND feed_stable_id IN (SELECT stable_id FROM feeds WHERE favorite=1) AND COALESCE(published_at,updated_at,inserted_at)>=?2 AND COALESCE(published_at,updated_at,inserted_at)<?3",params![now,start,end]),
            ArticleScope::Today { start, end } => transaction.execute("UPDATE articles SET is_read=1,modified_at=?1 WHERE is_read=0 AND COALESCE(published_at,updated_at,inserted_at)>=?2 AND COALESCE(published_at,updated_at,inserted_at)<?3", params![now,start,end]),
            ArticleScope::Later => transaction.execute("UPDATE articles SET is_read=1,modified_at=?1 WHERE is_read=0 AND stable_id IN (SELECT article_id FROM read_later)", [now]),
            ArticleScope::History => transaction.execute("UPDATE articles SET is_read=1,modified_at=?1 WHERE is_read=0 AND stable_id IN (SELECT article_id FROM reading_history)", [now]),
            ArticleScope::Continue => transaction.execute("UPDATE articles SET is_read=1,modified_at=?1 WHERE is_read=0 AND stable_id IN (SELECT article_id FROM unfinished)", [now]),
            ArticleScope::Starred => transaction.execute("UPDATE articles SET is_read=1,modified_at=?1 WHERE is_read=0 AND is_starred=1", [now]),
            ArticleScope::Feed(id) => transaction.execute("UPDATE articles SET is_read=1,modified_at=?1 WHERE is_read=0 AND feed_stable_id=?2", params![now,id]),
            ArticleScope::Folder(id) => transaction.execute("UPDATE articles SET is_read=1,modified_at=?1 WHERE is_read=0 AND feed_stable_id IN (SELECT stable_id FROM feeds WHERE folder_id=?2)", params![now,id]),
        }.map_err(sqlite)?;
        transaction.commit().map_err(sqlite)?;
        Ok(changed)
    }

    pub fn unread_count(&self, scope: ArticleScope<'_>) -> Result<i64, StorageError> {
        let (sql, value): (&str, Option<Value>) = match scope {
            ArticleScope::Filtered(filter) => {
                let mut values = vec![];
                let sql=filter.selection(&mut values)?;
                return self.connection.query_row(&format!("SELECT count(*) FROM articles WHERE is_read=0 AND rowid IN ({sql})"),params_from_iter(values), |row| row.get(0)).map_err(sqlite);
            }
            ArticleScope::Library | ArticleScope::Unread => {
                ("SELECT count(*) FROM articles WHERE is_read=0", None)
            }
            ArticleScope::Morning{start,end}=>return self.connection.query_row("SELECT count(*) FROM articles WHERE is_read=0 AND feed_stable_id IN (SELECT stable_id FROM feeds WHERE favorite=1) AND COALESCE(published_at,updated_at,inserted_at)>=?1 AND COALESCE(published_at,updated_at,inserted_at)<?2",params![start,end], |row|row.get(0)).map_err(sqlite),
            ArticleScope::Today { start, end } => return self.connection.query_row(
                "SELECT count(*) FROM articles WHERE is_read=0 AND COALESCE(published_at,updated_at,inserted_at)>=?1 AND COALESCE(published_at,updated_at,inserted_at)<?2",
                params![start,end], |row| row.get(0)).map_err(sqlite),
            ArticleScope::Later => ("SELECT count(*) FROM articles WHERE is_read=0 AND stable_id IN (SELECT article_id FROM read_later)",None),
            ArticleScope::History => ("SELECT count(*) FROM articles WHERE is_read=0 AND stable_id IN (SELECT article_id FROM reading_history)",None),
            ArticleScope::Continue => (
                "SELECT count(*) FROM articles WHERE is_read=0 AND stable_id IN (SELECT article_id FROM unfinished)",
                None,
            ),
            ArticleScope::Starred => (
                "SELECT count(*) FROM articles WHERE is_read=0 AND is_starred=1",
                None,
            ),
            ArticleScope::Feed(id) => (
                "SELECT count(*) FROM articles WHERE is_read=0 AND feed_stable_id=?1",
                Some(id.to_owned().into()),
            ),
            ArticleScope::Folder(id) => (
                "SELECT count(*) FROM articles a JOIN feeds f ON f.stable_id=a.feed_stable_id WHERE a.is_read=0 AND f.folder_id=?1",
                Some(id.into()),
            ),
        };
        if let Some(value) = value {
            self.connection
                .query_row(sql, [value], |row| row.get(0))
                .map_err(sqlite)
        } else {
            self.connection
                .query_row(sql, [], |row| row.get(0))
                .map_err(sqlite)
        }
    }

    pub fn unread_counts_by_feed(&self) -> Result<Vec<(String, i64)>, StorageError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT feeds.stable_id, COALESCE(counts.unread, 0)
                 FROM feeds
                 LEFT JOIN (
                     SELECT feed_stable_id, count(*) AS unread
                     FROM articles INDEXED BY articles_unread_feed_idx
                     WHERE is_read=0 GROUP BY feed_stable_id
                 ) counts ON counts.feed_stable_id=feeds.stable_id
                 WHERE feeds.archived=0 ORDER BY feeds.stable_id",
            )
            .map_err(sqlite)?;
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(sqlite)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sqlite)
    }

    /// Keep panel totals and folder rows on the same SQLite snapshot even if
    /// a refresh commits on another connection between the two queries.
    pub fn unread_snapshot(
        &self,
        limit: usize,
    ) -> Result<(i64, Vec<UnreadSummaryItem>), StorageError> {
        let snapshot = self.connection.unchecked_transaction().map_err(sqlite)?;
        let total = self.unread_count(ArticleScope::Unread)?;
        let folders = self.unread_folder_summary(limit)?;
        snapshot.commit().map_err(sqlite)?;
        Ok((total, folders))
    }

    pub fn unread_folder_summary(
        &self,
        limit: usize,
    ) -> Result<Vec<UnreadSummaryItem>, StorageError> {
        let limit = limit.clamp(1, 10) as i64;
        let mut statement = self
            .connection
            .prepare(
                "SELECT folders.id, folders.name, count(articles.stable_id) AS unread
             FROM folders
             JOIN feeds ON feeds.folder_id=folders.id
             JOIN articles ON articles.feed_stable_id=feeds.stable_id AND articles.is_read=0
             GROUP BY folders.id, folders.name
             HAVING unread > 0
             ORDER BY unread DESC, folders.name COLLATE NOCASE, folders.id
             LIMIT ?1",
            )
            .map_err(sqlite)?;
        statement
            .query_map([limit], |row| {
                Ok(UnreadSummaryItem {
                    folder_id: row.get(0)?,
                    folder_name: row.get(1)?,
                    unread: row.get(2)?,
                })
            })
            .map_err(sqlite)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sqlite)
    }

    pub fn cleanup_retention(
        &mut self,
        cutoff: i64,
        batch_size: usize,
    ) -> Result<usize, StorageError> {
        let limit = batch_size.clamp(1, 10_000) as i64;
        let transaction = self.connection.transaction().map_err(sqlite)?;
        let selection = "SELECT rowid FROM articles WHERE is_starred=0 AND NOT EXISTS (SELECT 1 FROM read_later r WHERE r.article_id=articles.stable_id) AND retention_at < ?1 ORDER BY retention_at,stable_id LIMIT ?2";
        transaction
            .execute(
                &format!("DELETE FROM article_fts WHERE rowid IN ({selection})"),
                params![cutoff, limit],
            )
            .map_err(sqlite)?;
        let deleted = transaction
            .execute(
                &format!("DELETE FROM articles WHERE rowid IN ({selection})"),
                params![cutoff, limit],
            )
            .map_err(sqlite)?;
        transaction.commit().map_err(sqlite)?;
        Ok(deleted)
    }

    pub fn cleanup_feed_retention(
        &mut self,
        feed_id: &str,
        cutoff: i64,
    ) -> Result<usize, StorageError> {
        let transaction = self.connection.transaction().map_err(sqlite)?;
        let selection = "SELECT rowid FROM articles WHERE feed_stable_id=?1 AND is_starred=0 AND NOT EXISTS (SELECT 1 FROM read_later r WHERE r.article_id=articles.stable_id) AND retention_at < ?2";
        transaction
            .execute(
                &format!("DELETE FROM article_fts WHERE rowid IN ({selection})"),
                params![feed_id, cutoff],
            )
            .map_err(sqlite)?;
        let deleted = transaction
            .execute(
                &format!("DELETE FROM articles WHERE rowid IN ({selection})"),
                params![feed_id, cutoff],
            )
            .map_err(sqlite)?;
        transaction.commit().map_err(sqlite)?;
        Ok(deleted)
    }

    pub fn article_page(
        &self,
        scope: ArticleScope<'_>,
        limit: usize,
        cursor: Option<&PageCursor>,
    ) -> Result<ArticlePage, StorageError> {
        let limit = limit.clamp(1, 200);
        let mut values = Vec::<Value>::new();
        let mut where_sql = String::from(" WHERE 1=1");
        let mut order = "COALESCE(a.published_at,a.updated_at,a.inserted_at)";
        let mut join = " LEFT JOIN unfinished p ON p.article_id=a.stable_id";
        let progress = if matches!(scope, ArticleScope::Morning { .. }) {
            ",p.progress,p.full_text,COALESCE(NULLIF(a.content,''),a.formatted_summary,a.summary,'')"
        } else {
            ",p.progress,p.full_text"
        };
        let mut later_join = "LEFT JOIN";
        match scope {
            ArticleScope::Library => {}
            ArticleScope::Filtered(filter) => filter.conditions(&mut where_sql, &mut values)?,

            ArticleScope::Today { start, end } | ArticleScope::Morning { start, end } => {
                if matches!(scope, ArticleScope::Morning { .. }) {
                    where_sql.push_str(" AND f.favorite=1");
                }
                where_sql.push_str(&format!(" AND {order} >= ? AND {order} < ?"));
                values.extend([Value::Integer(start), Value::Integer(end)]);
            }
            ArticleScope::Later => {
                order = "r.id";
                later_join = "JOIN";
            }
            ArticleScope::History => {
                order = "h.seq";
                join = " JOIN reading_history h ON h.article_id=a.stable_id LEFT JOIN unfinished p ON p.article_id=a.stable_id";
            }
            ArticleScope::Continue => {
                order = "p.reading_order";
                join = " JOIN unfinished p ON p.article_id=a.stable_id";
            }
            ArticleScope::Unread => where_sql.push_str(" AND a.is_read=0"),
            ArticleScope::Starred => where_sql.push_str(" AND a.is_starred=1"),
            ArticleScope::Feed(id) => {
                where_sql.push_str(" AND a.feed_stable_id=?");
                values.push(id.to_owned().into());
            }
            ArticleScope::Folder(id) => {
                where_sql.push_str(" AND f.folder_id=?");
                values.push(id.into());
            }
        }
        if let Some(cursor) = cursor {
            where_sql.push_str(&format!(
                " AND ({order} < ? OR ({order}=? AND a.stable_id < ?))"
            ));
            values.push(cursor.before_timestamp.into());
            values.push(cursor.before_timestamp.into());
            values.push(cursor.before_id.clone().into());
        }
        values.push(((limit + 1) as i64).into());
        let sql = format!(
            "SELECT a.stable_id,a.feed_stable_id,f.display_name,a.url,a.title,a.summary,a.published_at,a.updated_at,a.image_url,a.is_read,a.is_starred,{order},CASE WHEN r.id IS NOT NULL THEN r.document IS NOT NULL END{progress} FROM articles a JOIN feeds f ON f.stable_id=a.feed_stable_id{join} {later_join} read_later r ON r.article_id=a.stable_id{where_sql} ORDER BY {order} DESC,a.stable_id DESC LIMIT ?"
        );
        let mut statement = self.connection.prepare(&sql).map_err(sqlite)?;
        let mut items = statement
            .query_map(params_from_iter(values), map_projection)
            .map_err(sqlite)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sqlite)?;
        let has_more = items.len() > limit;
        if has_more {
            items.pop();
        }
        let next = has_more
            .then(|| {
                items.last().map(|item| PageCursor {
                    before_timestamp: item.sort_timestamp,
                    before_id: item.stable_id.clone(),
                })
            })
            .flatten();
        Ok(ArticlePage { items, next })
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<ArticleListItem>, StorageError> {
        Ok(self.search_page(query, limit, None)?.items)
    }

    /// Relevance order is independent of timestamps. Continue in that same
    /// order, using the stable ID as the final tie breaker.
    pub fn search_page(
        &self,
        query: &str,
        limit: usize,
        cursor: Option<&PageCursor>,
    ) -> Result<ArticlePage, StorageError> {
        let Some(query) = safe_fts_query(query) else {
            return Ok(ArticlePage {
                items: vec![],
                next: None,
            });
        };
        let limit = limit.clamp(1, 200);
        let offset = cursor.map_or(0, |c| c.before_timestamp.max(0));
        // update_fts indexes each article under its SQLite rowid. Use this
        // direct lookup while ranking, and fetch feed, queue and progress
        // details only for the requested page. Stable IDs break ranking ties.
        let mut statement = self.connection.prepare(
            "WITH hits AS MATERIALIZED (
                SELECT a.rowid AS id, bm25(article_fts) AS score,
                       (a.published_at IS NULL AND a.updated_at IS NULL) AS undated,
                       COALESCE(a.published_at,a.updated_at,a.inserted_at) AS stamp,
                       a.stable_id
                FROM article_fts x JOIN articles a ON a.rowid=x.rowid AND a.stable_id=x.article_id
                WHERE article_fts MATCH ?1
                ORDER BY score,undated,stamp DESC,a.stable_id DESC LIMIT ?2 OFFSET ?3
             )
             SELECT a.stable_id,a.feed_stable_id,f.display_name,a.url,a.title,a.summary,
                    a.published_at,a.updated_at,a.image_url,a.is_read,a.is_starred,h.stamp,
                    CASE WHEN r.id IS NOT NULL THEN r.document IS NOT NULL END,p.progress,p.full_text
             FROM hits h JOIN articles a ON a.rowid=h.id
             JOIN feeds f ON f.stable_id=a.feed_stable_id
             LEFT JOIN read_later r ON r.article_id=a.stable_id
             LEFT JOIN unfinished p ON p.article_id=a.stable_id
             ORDER BY h.score,h.undated,h.stamp DESC,h.stable_id DESC",
        ).map_err(|error| StorageError::Search(error.to_string()))?;
        let mut items = statement
            .query_map(params![query, limit as i64 + 1, offset], map_projection)
            .map_err(|error| StorageError::Search(error.to_string()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| StorageError::Search(error.to_string()))?;
        let next = if items.len() > limit {
            items.pop();
            Some(PageCursor {
                before_timestamp: offset.saturating_add(limit as i64),
                before_id: items[limit - 1].stable_id.clone(),
            })
        } else {
            None
        };
        Ok(ArticlePage { items, next })
    }

    /// A new queue entry gets its own generation, even after removal and re-saving.
    pub fn set_read_later(&self, id: &str, save: bool) -> Result<Option<i64>, StorageError> {
        if !save {
            self.connection
                .execute("DELETE FROM read_later WHERE article_id=?1", [id])
                .map_err(sqlite)?;
            return Ok(None);
        }
        self.connection.query_row(
            "INSERT INTO read_later(article_id) VALUES (?1) ON CONFLICT(article_id) DO NOTHING RETURNING id",
            [id], |row| row.get(0)).optional().map_err(sqlite)
    }

    pub fn store_offline(
        &self,
        id: &str,
        generation: i64,
        bytes: &[u8],
    ) -> Result<bool, StorageError> {
        self.write_offline(id, generation, bytes, true)
    }

    /// A slow automatic download may finish after a manual extraction.
    /// Check both the bookmark generation and the empty slot in one write.
    pub fn store_download_if_missing(
        &self,
        id: &str,
        generation: i64,
        bytes: &[u8],
    ) -> Result<bool, StorageError> {
        self.write_offline(id, generation, bytes, false)
    }

    fn write_offline(
        &self,
        id: &str,
        generation: i64,
        bytes: &[u8],
        replace: bool,
    ) -> Result<bool, StorageError> {
        if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
            return Err(StorageError::InvalidInput("invalid offline document size"));
        }
        self.connection
            .execute(
                "UPDATE read_later SET document=?3 WHERE article_id=?1 AND id=?2 AND (?4 OR document IS NULL)",
                params![id, generation, bytes, replace],
            )
            .map(|n| n == 1)
            .map_err(sqlite)
    }

    pub fn offline_document(&self, id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.connection
            .query_row(
                "SELECT document FROM read_later WHERE article_id=?1 AND document IS NOT NULL",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite)
    }

    pub fn reading_position(
        &self,
        id: &str,
        full_text: bool,
    ) -> Result<Option<ReadingPosition>, StorageError> {
        self.connection.query_row(
            "SELECT progress, paged, anchor FROM reading_positions WHERE article_id=?1 AND full_text=?2",
            params![id,full_text],
            |row| Ok(ReadingPosition { progress: row.get(0)?, paged: row.get(1)?, anchor: row.get(2)? }),
        ).optional().map_err(sqlite)
    }

    pub fn save_reading_position(
        &self,
        id: &str,
        full_text: bool,
        position: ReadingPosition,
    ) -> Result<(), StorageError> {
        if !(0.0..=1.0).contains(&position.progress) {
            return Err(StorageError::InvalidInput("invalid reading progress"));
        }
        // A background refresh can prune the story before this save runs.
        self.connection
            .execute(
                "INSERT INTO reading_positions(article_id, progress, paged, anchor, full_text, reading_order,position_ms)
             SELECT stable_id, ?2, ?3, ?4, ?5, (SELECT COALESCE(MAX(reading_order),0)+1 FROM reading_positions),max(CAST(unixepoch('subsec')*1000 AS INTEGER), (SELECT coalesce(max(position_ms),0)+1 FROM reading_positions WHERE article_id=?1)) FROM articles WHERE stable_id=?1
             ON CONFLICT(article_id, full_text) DO UPDATE SET progress=excluded.progress,
                paged=excluded.paged, anchor=excluded.anchor, reading_order=excluded.reading_order, position_ms=excluded.position_ms",
                params![
                    id,
                    position.progress,
                    position.paged,
                    position.anchor,
                    full_text
                ],
            )
            .map_err(sqlite)?;
        Ok(())
    }

    pub fn full_article(&self, stable_id: &str) -> Result<FullArticle, StorageError> {
        self.connection.query_row("SELECT a.stable_id,a.feed_stable_id,f.display_name,a.provider_id,a.url,a.title,a.author,a.summary,COALESCE(a.content,a.formatted_summary),a.published_at,a.updated_at,a.image_url,a.image_source,a.enclosure_url,a.enclosure_type,a.is_read,a.is_starred,a.inserted_at,r.id FROM articles a JOIN feeds f ON f.stable_id=a.feed_stable_id LEFT JOIN read_later r ON r.article_id=a.stable_id WHERE a.stable_id=?1", [stable_id], map_full_article).optional().map_err(sqlite)?.ok_or(StorageError::NotFound("article"))
    }

    pub fn set_article_image(&self, stable_id: &str, image_url: &str) -> Result<(), StorageError> {
        self.connection
            .execute(
                "UPDATE articles SET image_url=?1,image_source='open-graph' WHERE stable_id=?2 AND image_url IS NULL",
                params![image_url, stable_id],
            )
            .map_err(sqlite)?;
        Ok(())
    }

    pub fn import_opml(&mut self, input: &str, now: i64) -> Result<ImportStats, StorageError> {
        let library =
            opml::import(input).map_err(|error| StorageError::ImportExport(error.to_string()))?;
        self.merge_opml(library, now, DuplicatePolicy::UpdateFromFile)
    }

    /// Restoring an older snapshot adds missing subscriptions without undoing
    /// a newer folder assignment, feed address or custom name on this device.
    pub fn restore_opml(&mut self, input: &str, now: i64) -> Result<ImportStats, StorageError> {
        let library = opml::import_snapshot(input)
            .map_err(|error| StorageError::ImportExport(error.to_string()))?;
        self.merge_opml(library, now, DuplicatePolicy::KeepLocal)
    }

    fn merge_opml(
        &mut self,
        library: OpmlLibrary,
        now: i64,
        duplicates: DuplicatePolicy,
    ) -> Result<ImportStats, StorageError> {
        let transaction = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sqlite)?;
        let mut stats = ImportStats {
            failed_entries: library.failures.len(),
            ..ImportStats::default()
        };
        for feed in library.feeds {
            let stable = feed_id(&feed.feed_url);
            if transaction
                .execute(
                    "UPDATE feeds SET archived=0,modified_at=?2 WHERE stable_id=?1 AND archived=1",
                    params![stable, now],
                )
                .map_err(sqlite)?
                == 1
            {
                stats.feeds_added += 1;
                continue;
            }
            let exists: bool = transaction
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM feeds WHERE stable_id=?1)",
                    [&stable],
                    |row| row.get(0),
                )
                .map_err(sqlite)?;
            if exists && matches!(duplicates, DuplicatePolicy::KeepLocal) {
                stats.duplicates += 1;
                continue;
            }
            let mut parent = None;
            for name in &feed.folders {
                let before: bool = transaction.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE parent_id IS ?1 AND name=?2 COLLATE NOCASE)", params![parent,name], |row| row.get(0)).map_err(sqlite)?;
                let folder = ensure_folder(&transaction, name, parent, now)?;
                if !before {
                    stats.folders_created += 1;
                }
                parent = Some(folder.id);
            }
            if exists {
                stats.duplicates += 1;
                transaction.execute("UPDATE feeds SET folder_id=COALESCE(?1,folder_id),site_url=COALESCE(?2,site_url),fetch_url=?3,modified_at=?4 WHERE stable_id=?5",params![parent,feed.site_url,feed.feed_url,now,stable]).map_err(sqlite)?;
                continue;
            }
            let display = feed.custom_title.as_deref().unwrap_or(&feed.title);
            transaction.execute("INSERT INTO feeds(stable_id,normalized_url,fetch_url,site_url,display_name,publisher_name,custom_name,format,folder_id,created_at,modified_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10)",params![stable,normalize_url(&feed.feed_url),feed.feed_url,feed.site_url,display,feed.title,feed.custom_title,format_string(feed.format),parent,now]).map_err(sqlite)?;
            stats.feeds_added += 1;
        }
        transaction.commit().map_err(sqlite)?;
        Ok(stats)
    }

    pub fn export_opml_now(&self) -> Result<String, StorageError> {
        self.export_current(false)
    }

    /// A user-facing backup must be importable before replacing a file or
    /// sending it to relays. The raw OPML API can also serialize an empty DB.
    pub fn subscription_backup(&self) -> Result<String, StorageError> {
        self.export_current(true)
    }

    fn export_current(&self, require_feeds: bool) -> Result<String, StorageError> {
        let created = jiff::Timestamp::now()
            .strftime("%a, %d %b %Y %T +0000")
            .to_string();
        self.export_library(&created, require_feeds)
    }

    pub fn export_opml(&self, created_rfc2822: &str) -> Result<String, StorageError> {
        self.export_library(created_rfc2822, false)
    }

    fn export_library(
        &self,
        created_rfc2822: &str,
        require_feeds: bool,
    ) -> Result<String, StorageError> {
        // An import on another connection must not change folders between the reads.
        let snapshot = self.connection.unchecked_transaction().map_err(sqlite)?;
        let folders = self.list_folders()?;
        let feeds = self.list_feeds()?;
        snapshot.commit().map_err(sqlite)?;
        if require_feeds && feeds.is_empty() {
            return Err(StorageError::ImportExport(
                "Add a feed before creating a backup.".into(),
            ));
        }
        let by_id: HashMap<i64, FolderRecord> = folders
            .into_iter()
            .map(|folder| (folder.id, folder))
            .collect();
        let mut library = OpmlLibrary::default();
        for feed in feeds {
            let mut path = Vec::new();
            let mut parent = feed.folder_id;
            let mut guard = 0;
            while let Some(id) = parent {
                guard += 1;
                if guard > opml::MAX_FOLDER_DEPTH {
                    return Err(StorageError::Corruption("folder cycle".into()));
                }
                let folder = by_id
                    .get(&id)
                    .ok_or_else(|| StorageError::Corruption("orphan folder".into()))?;
                path.push(folder.name.clone());
                parent = folder.parent_id;
            }
            path.reverse();
            library.feeds.push(OpmlFeed {
                title: feed.publisher_name,
                feed_url: feed.fetch_url,
                site_url: feed.site_url,
                folders: path,
                format: feed.format,
                custom_title: feed.custom_name,
            });
        }
        if library.feeds.len() > opml::MAX_OPML_FEEDS {
            return Err(StorageError::ImportExport(
                "Too many feeds for one OPML backup.".into(),
            ));
        }
        let xml = opml::export(&library, created_rfc2822);
        if xml.len() > opml::MAX_OPML_BYTES {
            return Err(StorageError::ImportExport(
                "Backup exceeds the 4 MiB OPML import limit.".into(),
            ));
        }
        Ok(xml)
    }

    pub fn stats(&self) -> Result<LibraryStats, StorageError> {
        Ok(LibraryStats {
            read_later: count(&self.connection, "read_later")?,
            feeds: self
                .connection
                .query_row("SELECT count(*) FROM feeds WHERE archived=0", [], |r| {
                    r.get(0)
                })
                .map_err(sqlite)?,
            folders: count(&self.connection, "folders")?,
            articles: count(&self.connection, "articles")?,
            unread: self
                .connection
                .query_row("SELECT count(*) FROM articles WHERE is_read=0", [], |r| {
                    r.get(0)
                })
                .map_err(sqlite)?,
            starred: self
                .connection
                .query_row(
                    "SELECT count(*) FROM articles WHERE is_starred=1",
                    [],
                    |r| r.get(0),
                )
                .map_err(sqlite)?,
        })
    }

    pub fn integrity_check(&self) -> Result<(), StorageError> {
        let result: String = self
            .connection
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(sqlite)?;
        if result != "ok" {
            return Err(StorageError::Corruption(result));
        }
        let foreign: i64 = self
            .connection
            .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })
            .map_err(sqlite)?;
        let missing:i64=self.connection.query_row("SELECT count(*) FROM articles a LEFT JOIN article_fts x ON x.rowid=a.rowid WHERE x.rowid IS NULL",[],|r|r.get(0)).map_err(sqlite)?;
        let excess:i64=self.connection.query_row("SELECT count(*) FROM article_fts x LEFT JOIN articles a ON a.rowid=x.rowid WHERE a.rowid IS NULL",[],|r|r.get(0)).map_err(sqlite)?;
        if foreign + missing + excess != 0 {
            return Err(StorageError::Corruption(format!(
                "foreign={foreign} fts_missing={missing} fts_excess={excess}"
            )));
        }
        Ok(())
    }

    fn existing_article_ids(&self, feed_id: &str) -> Result<HashSet<String>, StorageError> {
        let mut statement = self
            .connection
            .prepare("SELECT stable_id FROM articles WHERE feed_stable_id=?1")
            .map_err(sqlite)?;
        statement
            .query_map([feed_id], |r| r.get(0))
            .map_err(sqlite)?
            .collect::<Result<_, _>>()
            .map_err(sqlite)
    }
}

fn upsert_parsed_feed(
    transaction: &Transaction<'_>,
    source_url: &str,
    prepared: &ingestion::IngestionResult,
    now: i64,
) -> Result<(), StorageError> {
    let feed = &prepared.feed;
    let publisher = checked_name(&feed.title, "feed title", MAX_FEED_NAME_CHARS)?;
    let normalized = normalize_url(source_url);
    validate_web_url(&normalized)?;
    let icons = (!feed.icon_candidates.is_empty()).then(|| feed.icon_candidates.join("\n"));
    transaction.execute("INSERT INTO feeds(stable_id,normalized_url,fetch_url,site_url,display_name,publisher_name,description,format,favicon_url,icon_candidates,feed_image_url,created_at,modified_at) VALUES(?1,?2,?3,?4,?5,?5,?6,?7,?8,?9,?10,?11,?11) ON CONFLICT(stable_id) DO UPDATE SET archived=0,normalized_url=excluded.normalized_url,site_url=COALESCE(excluded.site_url,feeds.site_url),publisher_name=excluded.publisher_name,display_name=COALESCE(feeds.custom_name,excluded.publisher_name),description=COALESCE(excluded.description,feeds.description),format=excluded.format,favicon_url=COALESCE(excluded.favicon_url,feeds.favicon_url),icon_candidates=COALESCE(excluded.icon_candidates,feeds.icon_candidates),feed_image_url=COALESCE(excluded.feed_image_url,feeds.feed_image_url),modified_at=excluded.modified_at",params![prepared.stable_feed_id,normalized,source_url,feed.site_url,publisher,feed.description,format_string(feed.format),feed.icon_candidates.first(),icons,feed.feed_image,now]).map_err(sqlite)?;
    refresh_feed_fts(transaction, &prepared.stable_feed_id)
}

fn upsert_article(
    transaction: &Transaction<'_>,
    incoming: &ingestion::IngestArticle,
    feed_id: &str,
    now: i64,
) -> Result<(), StorageError> {
    let article = &incoming.article;
    let (image_url, image_source) = article
        .image
        .as_ref()
        .map(|image| {
            (
                Some(image.url.as_str()),
                Some(image_source_string(image.source)),
            )
        })
        .unwrap_or((None, None));
    // Keep the original markup out of search and never let a summary-only
    // refresh replace a complete article. A headline-only update retains both.
    transaction
        .execute(
            "INSERT INTO articles(
             stable_id,feed_stable_id,provider_id,url,title,author,summary,content,
             published_at,updated_at,inserted_at,image_url,image_source,enclosure_url,
             enclosure_type,retention_at,modified_at,formatted_summary
         ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?11,?17)
         ON CONFLICT(stable_id) DO UPDATE SET
             url=COALESCE(excluded.url,articles.url),
             title=excluded.title,
             author=COALESCE(excluded.author,articles.author),
             summary=COALESCE(excluded.summary,articles.summary),
             formatted_summary=CASE
                 WHEN excluded.content IS NOT NULL OR articles.content IS NOT NULL THEN NULL
                 WHEN excluded.summary IS NULL AND excluded.formatted_summary IS NULL
                     THEN articles.formatted_summary
                 ELSE excluded.formatted_summary
             END,
             content=COALESCE(excluded.content,articles.content),
             published_at=COALESCE(excluded.published_at,articles.published_at),
             updated_at=COALESCE(excluded.updated_at,articles.updated_at),
             image_url=COALESCE(excluded.image_url,articles.image_url),
             image_source=COALESCE(excluded.image_source,articles.image_source),
             enclosure_url=COALESCE(excluded.enclosure_url,articles.enclosure_url),
             enclosure_type=COALESCE(excluded.enclosure_type,articles.enclosure_type),
             retention_at=COALESCE(excluded.published_at,articles.retention_at),
             modified_at=excluded.modified_at",
            params![
                incoming.stable_id,
                feed_id,
                incoming.provider_id,
                article.url,
                article.title,
                article.author,
                article.summary,
                article.content,
                article.published_at,
                article.updated_at,
                now,
                image_url,
                image_source,
                article.enclosure_url,
                article.enclosure_type,
                incoming.retention_timestamp,
                article.formatted_summary,
            ],
        )
        .map_err(sqlite)?;
    Ok(())
}

fn update_fts(
    transaction: &Transaction<'_>,
    id: &str,
    feed_name: &str,
) -> Result<(), StorageError> {
    let rowid: i64 = transaction
        .query_row(
            "SELECT rowid FROM articles WHERE stable_id=?1",
            [id],
            |row| row.get(0),
        )
        .map_err(|error| StorageError::Search(error.to_string()))?;
    transaction
        .execute("DELETE FROM article_fts WHERE rowid=?1", [rowid])
        .map_err(|e| StorageError::Search(e.to_string()))?;
    // A partial refresh can omit text retained by the article upsert.
    transaction
        .execute(
            "INSERT INTO article_fts(rowid,article_id,title,summary,content,feed_name)
             SELECT rowid,stable_id,title,summary,content,?2 FROM articles WHERE rowid=?1",
            params![rowid, feed_name],
        )
        .map_err(|e| StorageError::Search(e.to_string()))?;
    Ok(())
}
fn refresh_feed_fts(transaction: &Transaction<'_>, feed_id: &str) -> Result<(), StorageError> {
    // Avoid rewriting every indexed article when the feed name hasn't changed.
    transaction
        .execute(
            "UPDATE article_fts SET feed_name=(SELECT display_name FROM feeds WHERE stable_id=?1)
         WHERE rowid IN (SELECT rowid FROM articles WHERE feed_stable_id=?1)
         AND feed_name IS NOT (SELECT display_name FROM feeds WHERE stable_id=?1)",
            [feed_id],
        )
        .map_err(|e| StorageError::Search(e.to_string()))?;
    Ok(())
}

fn ensure_folder(
    transaction: &Transaction<'_>,
    name: &str,
    parent_id: Option<i64>,
    now: i64,
) -> Result<FolderRecord, StorageError> {
    if let Some(folder)=transaction.query_row("SELECT id,stable_id,name,parent_id,sort_order FROM folders WHERE parent_id IS ?1 AND name=?2 COLLATE NOCASE",params![parent_id,name],map_folder).optional().map_err(sqlite)? { return Ok(folder); }
    // Reserve an ID only for a new folder. The counter and the insert commit
    // together, even for nested folders created by an OPML restore.
    let id: i64 = transaction
        .query_row(
            "UPDATE folder_sequence SET last_id = last_id + 1
             WHERE singleton = 1 AND last_id < ?1 RETURNING last_id",
            [i64::MAX],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite)?
        .ok_or_else(|| StorageError::Constraint("no folder ID available".into()))?;
    let stable = format!("folder:v1:{id:016x}");
    transaction.execute("INSERT INTO folders(id,stable_id,name,parent_id,created_at,modified_at) VALUES(?1,?2,?3,?4,?5,?5)",params![id,stable,name,parent_id,now]).map_err(sqlite)?;
    Ok(FolderRecord {
        id,
        stable_id: stable,
        name: name.into(),
        parent_id,
        sort_order: 0,
    })
}
fn checked_name<'a>(
    value: &'a str,
    kind: &'static str,
    max_chars: usize,
) -> Result<&'a str, StorageError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max_chars || value.contains('\0') {
        Err(StorageError::InvalidInput(kind))
    } else {
        Ok(value)
    }
}
fn validate_web_url(value: &str) -> Result<(), StorageError> {
    if value.starts_with("http://") || value.starts_with("https://") {
        Ok(())
    } else {
        Err(StorageError::InvalidInput("feed URL"))
    }
}
fn safe_fts_query(value: &str) -> Option<String> {
    let terms: Vec<_> = value
        .split_whitespace()
        .filter(|v| !v.is_empty())
        .take(20)
        .map(|v| format!("\"{}\"*", v.replace('"', "\"\"")))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" AND "))
}
fn format_string(value: FeedFormat) -> &'static str {
    match value {
        FeedFormat::Rss => "rss",
        FeedFormat::Atom => "atom",
        FeedFormat::Json => "json",
    }
}
fn parse_format(value: String) -> Result<FeedFormat, rusqlite::Error> {
    match value.as_str() {
        "rss" => Ok(FeedFormat::Rss),
        "atom" => Ok(FeedFormat::Atom),
        "json" => Ok(FeedFormat::Json),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}
fn image_source_string(value: ImageSource) -> &'static str {
    match value {
        ImageSource::InlineHtml => "inline",
        ImageSource::MediaThumbnail => "media-thumbnail",
        ImageSource::MediaContent => "media-content",
        ImageSource::Enclosure => "enclosure",
        ImageSource::JsonImage => "json-image",
    }
}
fn map_folder(row: &Row<'_>) -> rusqlite::Result<FolderRecord> {
    Ok(FolderRecord {
        id: row.get(0)?,
        stable_id: row.get(1)?,
        name: row.get(2)?,
        parent_id: row.get(3)?,
        sort_order: row.get(4)?,
    })
}
fn map_feed(row: &Row<'_>) -> rusqlite::Result<FeedRecord> {
    Ok(FeedRecord {
        stable_id: row.get(0)?,
        normalized_url: row.get(1)?,
        fetch_url: row.get(2)?,
        effective_fetch_url: row.get(3)?,
        site_url: row.get(4)?,
        display_name: row.get(5)?,
        publisher_name: row.get(6)?,
        custom_name: row.get(7)?,
        format: parse_format(row.get(8)?)?,
        folder_id: row.get(9)?,
        favicon_url: row.get(10)?,
        feed_image_url: row.get(11)?,
        etag: row.get(12)?,
        last_modified: row.get(13)?,
        last_refresh_attempt_at: row.get(14)?,
        last_refresh_at: row.get(15)?,
        last_http_status: row
            .get::<_, Option<i64>>(16)?
            .and_then(|value| u16::try_from(value).ok()),
        consecutive_failures: row.get::<_, i64>(17)?.try_into().unwrap_or(u32::MAX),
        last_refresh_status: row.get(18)?,
        favorite: row.get(19)?,
        notify: row.get(20)?,
    })
}
fn map_projection(row: &Row<'_>) -> rusqlite::Result<ArticleListItem> {
    // Only Morning Edition requests the extra column. Count once in the
    // storage worker without keeping the article body in the headline list.
    let edition_words = if row.as_ref().column_count() > 15 {
        let value: String = row.get(15)?;
        let mut tag = false;
        value
            .split(|c: char| {
                if c == '<' {
                    tag = true;
                }
                let skip = tag || c.is_whitespace();
                if c == '>' {
                    tag = false;
                }
                skip
            })
            .filter(|word| !word.is_empty())
            .count()
    } else {
        0
    };
    Ok(ArticleListItem {
        edition_words,
        stable_id: row.get(0)?,
        feed_stable_id: row.get(1)?,
        feed_name: row.get(2)?,
        article_url: row.get(3)?,
        title: row.get(4)?,
        summary: row.get(5)?,
        published_at: row.get(6)?,
        updated_at: row.get(7)?,
        thumbnail_url: row.get(8)?,
        is_unread: !row.get::<_, bool>(9)?,
        is_starred: row.get(10)?,
        sort_timestamp: row.get(11)?,
        later: row.get(12)?,
        resume: match row.get::<_, Option<f32>>(13)? {
            Some(v) => Some(ResumePoint::new(v, row.get(14)?)),
            None => None,
        },
    })
}
fn map_full_article(row: &Row<'_>) -> rusqlite::Result<FullArticle> {
    Ok(FullArticle {
        stable_id: row.get(0)?,
        feed_stable_id: row.get(1)?,
        feed_name: row.get(2)?,
        provider_id: row.get(3)?,
        url: row.get(4)?,
        title: row.get(5)?,
        author: row.get(6)?,
        summary: row.get(7)?,
        content: row.get(8)?,
        published_at: row.get(9)?,
        inserted_at: row.get(17)?,
        updated_at: row.get(10)?,
        image_url: row.get(11)?,
        image_source: row.get(12)?,
        enclosure_url: row.get(13)?,
        enclosure_type: row.get(14)?,
        is_read: row.get(15)?,
        is_starred: row.get(16)?,
        later_id: row.get(18)?,
    })
}
fn count(connection: &Connection, table: &str) -> Result<i64, StorageError> {
    let sql = format!("SELECT count(*) FROM {table}");
    connection.query_row(&sql, [], |r| r.get(0)).map_err(sqlite)
}
