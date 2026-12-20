use crate::error::StorageError;
use rusqlite::Connection;
use std::time::Duration;

pub const SCHEMA_VERSION: i64 = 11;

const MIGRATION_1: &str = r#"
CREATE TABLE folders (
    id INTEGER PRIMARY KEY,
    stable_id TEXT NOT NULL UNIQUE CHECK(length(stable_id) BETWEEN 1 AND 200),
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 500),
    parent_id INTEGER REFERENCES folders(id) ON DELETE SET NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    modified_at INTEGER NOT NULL,
    UNIQUE(parent_id, name COLLATE NOCASE)
);

CREATE TABLE feeds (
    stable_id TEXT PRIMARY KEY CHECK(length(stable_id) BETWEEN 1 AND 200),
    normalized_url TEXT NOT NULL UNIQUE CHECK(length(normalized_url) BETWEEN 1 AND 4096),
    fetch_url TEXT NOT NULL CHECK(length(fetch_url) BETWEEN 1 AND 4096),
    site_url TEXT,
    display_name TEXT NOT NULL CHECK(length(display_name) BETWEEN 1 AND 1000),
    publisher_name TEXT NOT NULL CHECK(length(publisher_name) BETWEEN 1 AND 1000),
    custom_name TEXT,
    description TEXT,
    format TEXT NOT NULL CHECK(format IN ('rss', 'atom', 'json')),
    folder_id INTEGER REFERENCES folders(id) ON DELETE SET NULL,
    favicon_url TEXT,
    icon_candidates TEXT,
    feed_image_url TEXT,
    etag TEXT,
    last_modified TEXT,
    last_refresh_at INTEGER,
    last_refresh_status TEXT,
    created_at INTEGER NOT NULL,
    modified_at INTEGER NOT NULL
);

CREATE TABLE articles (
    stable_id TEXT PRIMARY KEY CHECK(length(stable_id) BETWEEN 1 AND 200),
    feed_stable_id TEXT NOT NULL REFERENCES feeds(stable_id) ON DELETE CASCADE,
    provider_id TEXT,
    url TEXT,
    title TEXT NOT NULL CHECK(length(title) BETWEEN 1 AND 4000),
    author TEXT,
    summary TEXT,
    content TEXT,
    published_at INTEGER,
    updated_at INTEGER,
    inserted_at INTEGER NOT NULL,
    image_url TEXT,
    image_source TEXT,
    enclosure_url TEXT,
    enclosure_type TEXT,
    is_read INTEGER NOT NULL DEFAULT 0 CHECK(is_read IN (0, 1)),
    is_starred INTEGER NOT NULL DEFAULT 0 CHECK(is_starred IN (0, 1)),
    retention_at INTEGER NOT NULL,
    modified_at INTEGER NOT NULL
);

CREATE INDEX feeds_folder_idx ON feeds(folder_id, display_name, stable_id);
CREATE INDEX articles_feed_order_idx ON articles(feed_stable_id, published_at DESC, inserted_at DESC, stable_id DESC);
CREATE INDEX articles_library_order_idx ON articles(COALESCE(published_at, inserted_at) DESC, stable_id DESC);
CREATE INDEX articles_unread_order_idx ON articles(is_read, COALESCE(published_at, inserted_at) DESC, stable_id DESC);
CREATE INDEX articles_starred_order_idx ON articles(is_starred, COALESCE(published_at, inserted_at) DESC, stable_id DESC);
CREATE INDEX articles_retention_idx ON articles(is_starred, retention_at, stable_id);

CREATE VIRTUAL TABLE article_fts USING fts5(
    article_id UNINDEXED,
    title,
    summary,
    content,
    feed_name,
    tokenize = 'unicode61 remove_diacritics 2'
);
"#;

const MIGRATION_2: &str = r#"
ALTER TABLE feeds ADD COLUMN last_refresh_attempt_at INTEGER;
ALTER TABLE feeds ADD COLUMN last_http_status INTEGER;
ALTER TABLE feeds ADD COLUMN consecutive_failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE feeds ADD COLUMN last_refresh_error TEXT;
ALTER TABLE feeds ADD COLUMN effective_fetch_url TEXT;
"#;

// Earlier beta builds could persist articles before all publisher date formats
// were understood. Conditional requests then kept those rows undated forever.
// Clear validators once for affected feeds so their next ordinary refresh can
// safely reparse the current document. No subscriptions or article state move.
const MIGRATION_3: &str = r#"
UPDATE feeds
SET etag = NULL, last_modified = NULL
WHERE EXISTS (
    SELECT 1 FROM articles
    WHERE articles.feed_stable_id = feeds.stable_id
      AND articles.published_at IS NULL
      AND articles.updated_at IS NULL
);

DROP INDEX articles_feed_order_idx;
DROP INDEX articles_library_order_idx;
DROP INDEX articles_unread_order_idx;
DROP INDEX articles_starred_order_idx;
CREATE INDEX articles_feed_order_idx ON articles(feed_stable_id, COALESCE(published_at, updated_at, inserted_at) DESC, stable_id DESC);
CREATE INDEX articles_library_order_idx ON articles(COALESCE(published_at, updated_at, inserted_at) DESC, stable_id DESC);
CREATE INDEX articles_unread_order_idx ON articles(is_read, COALESCE(published_at, updated_at, inserted_at) DESC, stable_id DESC);
CREATE INDEX articles_starred_order_idx ON articles(is_starred, COALESCE(published_at, updated_at, inserted_at) DESC, stable_id DESC);
"#;

// A panel can still hold a deleted folder's ID. Track the highest allocated
// ID independently without rebuilding folders or changing any references.
const MIGRATION_4: &str = r#"
CREATE TABLE folder_sequence (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    last_id INTEGER NOT NULL CHECK(last_id >= 0)
);
INSERT INTO folder_sequence(singleton, last_id)
SELECT 1, COALESCE(MAX(id), 0) FROM folders WHERE id > 0;
"#;

// The count query groups only unread rows. Keep its index small for
// long-lived libraries with a large read archive.
const MIGRATION_5: &str = r#"
CREATE INDEX articles_unread_feed_idx ON articles(feed_stable_id) WHERE is_read=0;
CREATE TABLE reading_positions (
    article_id TEXT NOT NULL REFERENCES articles(stable_id) ON DELETE CASCADE,
    full_text INTEGER NOT NULL CHECK(full_text IN (0, 1)),
    progress REAL NOT NULL CHECK(progress BETWEEN 0 AND 1),
    paged INTEGER NOT NULL CHECK(paged IN (0, 1)),
    anchor INTEGER CHECK(anchor >= 0),
    PRIMARY KEY(article_id, full_text)
) WITHOUT ROWID;
"#;

// A sequence number orders position writes even within the same second.
// Older libraries had no reading timestamps. Prefer a full story on ties.
const MIGRATION_6: &str = r#"
ALTER TABLE reading_positions ADD COLUMN reading_order INTEGER NOT NULL DEFAULT 0;
CREATE INDEX positions_recent_idx ON reading_positions(reading_order DESC, article_id DESC);
CREATE VIEW unfinished AS
SELECT p.* FROM reading_positions p
WHERE p.progress > 0 AND p.progress < 1
AND NOT EXISTS (
    SELECT 1 FROM reading_positions newer WHERE newer.article_id=p.article_id
    AND newer.progress > 0 AND (newer.reading_order > p.reading_order
         OR (newer.reading_order=p.reading_order AND newer.full_text > p.full_text))
);
"#;

const MIGRATION_7: &str = r#"
CREATE TABLE read_later (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    article_id TEXT NOT NULL UNIQUE REFERENCES articles(stable_id) ON DELETE CASCADE,
    document BLOB
);
CREATE INDEX articles_timeline_idx ON articles(COALESCE(published_at, updated_at, inserted_at) DESC, stable_id DESC);
"#;

// Source identifiers deliberately survive deletion. A missing source must
// match nothing, never broaden a saved rule to the entire library.
const MIGRATION_8: &str = r#"
CREATE TABLE smart_folders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK(length(name) BETWEEN 1 AND 80),
    terms TEXT NOT NULL,
    feed_id TEXT,
    folder_id TEXT,
    days INTEGER NOT NULL CHECK(days IN (0,1,7,30)),
    unread INTEGER NOT NULL,
    starred INTEGER NOT NULL,
    later INTEGER NOT NULL,
    CHECK(feed_id IS NULL OR folder_id IS NULL)
);
"#;

const MIGRATION_9: &str = r#"
ALTER TABLE feeds ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;
ALTER TABLE feeds ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0;
ALTER TABLE feeds ADD COLUMN notify INTEGER NOT NULL DEFAULT 0;
ALTER TABLE read_later ADD COLUMN retry_after INTEGER NOT NULL DEFAULT 0;
ALTER TABLE read_later ADD COLUMN failed_attempts INTEGER NOT NULL DEFAULT 0;
CREATE TABLE reader_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
ALTER TABLE articles ADD COLUMN read_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE articles ADD COLUMN star_ms INTEGER NOT NULL DEFAULT 0;
UPDATE articles SET read_ms=CASE WHEN is_read THEN modified_at*1000 ELSE 0 END,
    star_ms=CASE WHEN is_starred THEN modified_at*1000 ELSE 0 END WHERE is_read OR is_starred;
ALTER TABLE reading_positions ADD COLUMN position_ms INTEGER NOT NULL DEFAULT 1;
CREATE TRIGGER stamp_read AFTER UPDATE OF is_read ON articles
 WHEN OLD.is_read!=NEW.is_read AND OLD.read_ms=NEW.read_ms BEGIN
 UPDATE articles SET read_ms=max(OLD.read_ms+1,CAST(unixepoch('subsec')*1000 AS INTEGER)) WHERE rowid=NEW.rowid;
END;
CREATE TRIGGER stamp_star AFTER UPDATE OF is_starred ON articles
 WHEN OLD.is_starred!=NEW.is_starred AND OLD.star_ms=NEW.star_ms BEGIN
 UPDATE articles SET star_ms=max(OLD.star_ms+1,CAST(unixepoch('subsec')*1000 AS INTEGER)) WHERE rowid=NEW.rowid;
END;
"#;

// A flattened preview cannot tell us where the publisher put paragraph breaks.
// Request one fresh copy on normal refresh, only for affected subscriptions.
const MIGRATION_10: &str = r#"
ALTER TABLE articles ADD COLUMN formatted_summary TEXT;
UPDATE feeds SET etag=NULL, last_modified=NULL
WHERE archived=0 AND format IN ('rss','atom')
  AND (etag IS NOT NULL OR last_modified IS NOT NULL)
  AND EXISTS (
    SELECT 1 FROM articles WHERE feed_stable_id=feeds.stable_id
      AND content IS NULL AND summary IS NOT NULL
  );
"#;

const MIGRATION_11: &str = r#"
CREATE TABLE reading_history (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    article_id TEXT NOT NULL UNIQUE REFERENCES articles(stable_id) ON DELETE CASCADE
);
"#;

pub(crate) fn configure(connection: &Connection) -> Result<(), StorageError> {
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|error| StorageError::Open(error.to_string()))?;
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(|error| StorageError::Open(error.to_string()))?;
    // Concurrent first opens can return SQLITE_BUSY on the WAL transition
    // without invoking SQLite's busy handler.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match connection.pragma_update(None, "journal_mode", "WAL") {
            Ok(()) => break,
            Err(error)
                if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20))
            }
            Err(error) => return Err(StorageError::Open(error.to_string())),
        }
    }
    connection
        .pragma_update(None, "synchronous", "NORMAL")
        .map_err(|error| StorageError::Open(error.to_string()))?;
    connection
        .pragma_update(None, "temp_store", "MEMORY")
        .map_err(|error| StorageError::Open(error.to_string()))?;
    Ok(())
}

pub(crate) fn migrate(connection: &mut Connection) -> Result<(), StorageError> {
    let version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|error| StorageError::Migration(error.to_string()))?;
    if version > SCHEMA_VERSION {
        return Err(StorageError::UnsupportedSchema(version));
    }
    if version == SCHEMA_VERSION {
        return Ok(());
    }
    let mut batch = String::new();
    for (target, sql) in [
        (1, MIGRATION_1),
        (2, MIGRATION_2),
        (3, MIGRATION_3),
        (4, MIGRATION_4),
        (5, MIGRATION_5),
        (6, MIGRATION_6),
        (7, MIGRATION_7),
        (8, MIGRATION_8),
        (9, MIGRATION_9),
        (10, MIGRATION_10),
        (11, MIGRATION_11),
    ] {
        if version < target {
            batch.push_str(sql);
            batch.push_str(";\n");
        }
    }
    // Commit the entire upgrade together. Concurrent openers must never
    // back up a half-migrated database.
    apply_migration(connection, SCHEMA_VERSION, &batch)
}

fn apply_migration(
    connection: &mut Connection,
    version: i64,
    sql: &str,
) -> Result<(), StorageError> {
    let transaction = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|error| StorageError::Migration(error.to_string()))?;
    // Another opener can finish this migration while we wait for the write lock.
    let current: i64 = transaction
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|error| StorageError::Migration(error.to_string()))?;
    if current >= version {
        return Ok(());
    }
    if current > 0
        && version == SCHEMA_VERSION
        && let Some(path) = transaction.path().filter(|s| !s.is_empty())
    {
        super::backup::before_upgrade(std::path::Path::new(path), current).map_err(|e| {
            StorageError::Migration(format!(
                "Could not save the pre-upgrade copy. Your library has not been upgraded. {e}"
            ))
        })?;
    }
    transaction
        .execute_batch(sql)
        .map_err(|error| StorageError::Migration(error.to_string()))?;
    transaction
        .pragma_update(None, "user_version", version)
        .map_err(|error| StorageError::Migration(error.to_string()))?;
    transaction
        .commit()
        .map_err(|error| StorageError::Migration(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_upgrade_preserves_one_verified_old_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.sqlite3");
        let mut c = Connection::open(&path).unwrap();
        configure(&c).unwrap();
        apply_migration(&mut c, 1, MIGRATION_1).unwrap();
        c.execute_batch("CREATE TABLE sentinel(value TEXT); INSERT INTO sentinel VALUES('saved');")
            .unwrap();
        std::thread::scope(|threads| {
            for _ in 0..3 {
                threads.spawn(|| {
                    crate::Library::open(&path).unwrap();
                });
            }
        });
        let copies: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|f| f.file_name().to_string_lossy().contains("pre-v1-"))
            .collect();
        assert_eq!(copies.len(), 1);
        let copy = Connection::open_with_flags(
            copies[0].path(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        assert_eq!(
            copy.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            copy.query_row("SELECT value FROM sentinel", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "saved"
        );
    }

    #[test]
    fn failed_migration_rolls_back_ddl_and_version() {
        let mut connection = Connection::open_in_memory().unwrap();
        let result = apply_migration(&mut connection, 1, "CREATE TABLE partial(id); INVALID SQL;");
        assert!(result.is_err());
        let exists: i64 = connection
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='partial'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!((exists, version), (0, 0));
    }

    #[test]
    fn version_one_upgrades_to_current_schema_transactionally() {
        let mut connection = Connection::open_in_memory().unwrap();
        configure(&connection).unwrap();
        apply_migration(&mut connection, 1, MIGRATION_1).unwrap();
        migrate(&mut connection).unwrap();
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        let columns: i64 = connection
            .query_row(
                "SELECT count(*) FROM pragma_table_info('feeds') WHERE name IN ('last_refresh_attempt_at','last_http_status','consecutive_failures','last_refresh_error','effective_fetch_url')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!((version, columns), (SCHEMA_VERSION, 5));
    }

    #[test]
    fn upgrade_keeps_two_positions_but_offers_one_story() {
        let mut c = Connection::open_in_memory().unwrap();
        configure(&c).unwrap();
        for (i, sql) in [
            MIGRATION_1,
            MIGRATION_2,
            MIGRATION_3,
            MIGRATION_4,
            MIGRATION_5,
        ]
        .into_iter()
        .enumerate()
        {
            apply_migration(&mut c, i as i64 + 1, sql).unwrap();
        }
        c.execute_batch("INSERT INTO feeds(stable_id,normalized_url,fetch_url,display_name,publisher_name,format,created_at,modified_at)
             VALUES ('a','https://a.test/feed','https://a.test/feed','A','A','rss',10,10);
             INSERT INTO articles(stable_id,feed_stable_id,title,inserted_at,is_read,is_starred,retention_at,modified_at)
             VALUES ('saved','a','Story',10,1,1,10,10);
             INSERT INTO article_fts(article_id,title,feed_name) VALUES ('saved','Story','A');
             INSERT INTO reading_positions VALUES ('saved',0,0.22,0,NULL),('saved',1,0.45,1,534);").unwrap();
        migrate(&mut c).unwrap();
        let library = crate::Library { connection: c };
        let page = library
            .article_page(crate::ArticleScope::Continue, 10, None)
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(
            page.items[0].resume,
            Some(crate::ResumePoint {
                percent: 45,
                full_text: true
            })
        );
        assert!(page.items[0].is_starred);
        assert_eq!(
            library
                .reading_position("saved", false)
                .unwrap()
                .unwrap()
                .progress,
            0.22
        );
        assert_eq!(
            library
                .reading_position("saved", true)
                .unwrap()
                .unwrap()
                .anchor,
            Some(534)
        );
        library.integrity_check().unwrap();
    }

    #[test]
    fn version_five_upgrades_an_existing_library_and_cleans_up_positions() {
        let mut c = Connection::open_in_memory().unwrap();
        configure(&c).unwrap();
        for (version, sql) in [
            (1, MIGRATION_1),
            (2, MIGRATION_2),
            (3, MIGRATION_3),
            (4, MIGRATION_4),
        ] {
            apply_migration(&mut c, version, sql).unwrap();
        }
        c.execute_batch("INSERT INTO feeds(stable_id,normalized_url,fetch_url,display_name,publisher_name,format,created_at,modified_at)
             VALUES ('a','https://a.test/feed','https://a.test/feed','A','A','rss',10,10);
             INSERT INTO articles(stable_id,feed_stable_id,title,inserted_at,is_read,is_starred,retention_at,modified_at)
             VALUES ('saved','a','Story',10,0,1,10,10);").unwrap();
        migrate(&mut c).unwrap();
        let mut library = crate::Library { connection: c };
        assert_eq!(
            library.unread_counts_by_feed().unwrap(),
            vec![("a".into(), 1)]
        );
        assert!(library.full_article("saved").unwrap().is_starred);
        assert_eq!(library.reading_position("saved", false).unwrap(), None);
        let feed = crate::ReadingPosition {
            progress: 0.2,
            ..Default::default()
        };
        let full = crate::ReadingPosition {
            progress: 0.4,
            paged: true,
            anchor: Some(412),
        };
        library.save_reading_position("saved", false, feed).unwrap();
        library.save_reading_position("saved", true, full).unwrap();
        assert_eq!(
            library.reading_position("saved", false).unwrap(),
            Some(feed)
        );
        assert_eq!(library.reading_position("saved", true).unwrap(), Some(full));
        library.remove_subscription("a").unwrap();
        library.save_reading_position("saved", false, feed).unwrap();
        assert_eq!(library.reading_position("saved", false).unwrap(), None);
        assert_eq!(library.reading_position("saved", true).unwrap(), None);
    }

    #[test]
    fn version_four_preserves_existing_folders_and_seeds_the_counter() {
        let mut connection = Connection::open_in_memory().unwrap();
        configure(&connection).unwrap();
        apply_migration(&mut connection, 1, MIGRATION_1).unwrap();
        apply_migration(&mut connection, 2, MIGRATION_2).unwrap();
        apply_migration(&mut connection, 3, MIGRATION_3).unwrap();
        connection
            .execute_batch(
                "INSERT INTO folders(id, stable_id, name, parent_id, created_at, modified_at)
                 VALUES (3, 'parent', 'News', NULL, 1, 1), (42, 'child', 'Local', 3, 1, 1);
                 INSERT INTO feeds(stable_id, normalized_url, fetch_url, display_name,
                                   publisher_name, format, folder_id, created_at, modified_at)
                 VALUES ('feed', 'https://example.org/feed', 'https://example.org/feed',
                         'News', 'News', 'rss', 42, 1, 1);",
            )
            .unwrap();
        migrate(&mut connection).unwrap();
        let mut library = crate::Library { connection };
        let folders = library.list_folders().unwrap();
        let child = folders.iter().find(|folder| folder.id == 42).unwrap();
        assert_eq!(child.stable_id, "child");
        assert_eq!(child.parent_id, Some(3));
        assert_eq!(library.feed("feed").unwrap().folder_id, Some(42));
        library.delete_folder(42).unwrap();
        assert_eq!(library.create_folder("World", None, 2).unwrap().id, 43);
        library.integrity_check().unwrap();
    }

    #[test]
    fn refreshes_flattened_descriptions_once_without_invalidating_full_stories() {
        let mut c = Connection::open_in_memory().unwrap();
        configure(&c).unwrap();
        for (version, sql) in [
            (1, MIGRATION_1),
            (2, MIGRATION_2),
            (3, MIGRATION_3),
            (4, MIGRATION_4),
            (5, MIGRATION_5),
            (6, MIGRATION_6),
            (7, MIGRATION_7),
            (8, MIGRATION_8),
            (9, MIGRATION_9),
        ] {
            apply_migration(&mut c, version, sql).unwrap();
        }
        c.execute_batch("
            INSERT INTO feeds(stable_id,normalized_url,fetch_url,display_name,publisher_name,format,etag,last_modified,created_at,modified_at)
            VALUES ('plain','https://one.example','https://one.example','One','One','rss','a','d',1,1),
                   ('full','https://two.example','https://two.example','Two','Two','atom','b','e',1,1);
            INSERT INTO articles(stable_id,feed_stable_id,title,summary,content,inserted_at,retention_at,modified_at)
            VALUES ('one','plain','One','Preview',NULL,1,1,1),
                   ('two','full','Two','Preview','<p>Full</p>',1,1,1);
        ").unwrap();
        migrate(&mut c).unwrap();
        let cached = |c: &Connection, id: &str| {
            c.query_row(
                "SELECT etag,last_modified FROM feeds WHERE stable_id=?1",
                [id],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                    ))
                },
            )
            .unwrap()
        };
        assert_eq!(cached(&c, "plain"), (None, None));
        assert_eq!(cached(&c, "full"), (Some("b".into()), Some("e".into())));
        c.execute("UPDATE feeds SET etag='new' WHERE stable_id='plain'", [])
            .unwrap();
        migrate(&mut c).unwrap();
        assert_eq!(cached(&c, "plain"), (Some("new".into()), None));
    }

    #[test]
    fn version_three_refetches_only_feeds_with_undated_articles() {
        let mut connection = Connection::open_in_memory().unwrap();
        configure(&connection).unwrap();
        apply_migration(&mut connection, 1, MIGRATION_1).unwrap();
        apply_migration(&mut connection, 2, MIGRATION_2).unwrap();
        connection.execute_batch(
            r#"
            INSERT INTO feeds(stable_id,normalized_url,fetch_url,display_name,publisher_name,format,etag,last_modified,created_at,modified_at)
            VALUES ('undated','https://undated.example/feed','https://undated.example/feed','Undated','Undated','rss','etag-a','date-a',1,1),
                   ('dated','https://dated.example/feed','https://dated.example/feed','Dated','Dated','rss','etag-b','date-b',1,1);
            INSERT INTO articles(stable_id,feed_stable_id,title,published_at,inserted_at,is_read,is_starred,retention_at,modified_at)
            VALUES ('article-a','undated','Undated article',NULL,10,0,0,10,10),
                   ('article-b','dated','Dated article',9,10,0,0,10,10);
            "#,
        ).unwrap();

        migrate(&mut connection).unwrap();

        let undated: (Option<String>, Option<String>) = connection
            .query_row(
                "SELECT etag,last_modified FROM feeds WHERE stable_id='undated'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let dated: (Option<String>, Option<String>) = connection
            .query_row(
                "SELECT etag,last_modified FROM feeds WHERE stable_id='dated'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(undated, (None, None));
        assert_eq!(dated, (Some("etag-b".into()), Some("date-b".into())));
    }
}
