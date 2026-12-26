use feedlizard_core::{domain::RETENTION_SECONDS, identity::feed_id, opml, parser::FeedFormat};
use feedlizard_storage::{ArticleScope, Library, RefreshMetadata, SCHEMA_VERSION, StorageError};
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const JSON: &str = include_str!("../../../fixtures/compatibility/json-feed.json");
const OPML: &str = include_str!("../../../fixtures/compatibility/library.opml");
static NEXT: AtomicU64 = AtomicU64::new(1);

struct DatabasePath(PathBuf);
impl DatabasePath {
    fn new(label: &str) -> Self {
        Self(std::env::temp_dir().join(format!(
            "feedlizard-{label}-{}-{}.sqlite",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
}
impl AsRef<Path> for DatabasePath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}
impl Drop for DatabasePath {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{}", self.0.display(), suffix));
        }
    }
}

#[test]
fn concurrent_first_launch_opens_one_complete_library() {
    let path = DatabasePath::new("parallel-open");
    let barrier = std::sync::Barrier::new(6);
    std::thread::scope(|threads| {
        for _ in 0..6 {
            threads.spawn(|| {
                barrier.wait();
                let library = Library::open(&path).unwrap();
                assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
            });
        }
    });
}

#[test]
fn current_opml_export_records_the_time_it_was_created() {
    let path = DatabasePath::new("opml-export-time");
    let library = Library::open(&path).unwrap();
    let timestamp = || jiff::Timestamp::now().as_second();
    let before = timestamp();
    let xml = library.export_opml_now().unwrap();
    let after = timestamp();
    let date = xml
        .split_once("<dateCreated>")
        .unwrap()
        .1
        .split_once("</dateCreated>")
        .unwrap()
        .0;
    let exported = jiff::fmt::rfc2822::DateTimeParser::new()
        .parse_timestamp(date)
        .unwrap()
        .as_second();
    assert!((before..=after).contains(&exported));
}

#[test]
fn fresh_database_has_current_schema_configuration_and_fts() {
    let path = DatabasePath::new("schema");
    let library = Library::open(&path).unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    library.integrity_check().unwrap();
    let connection = Connection::open(&path).unwrap();
    let foreign: i64 = connection
        .pragma_query_value(None, "foreign_keys", |r| r.get(0))
        .unwrap();
    let journal: String = connection
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(foreign, 1); // bundled SQLite defaults to foreign-key enforcement
    assert_eq!(journal.to_ascii_lowercase(), "wal");
    assert!(
        connection
            .query_row(
                "SELECT count(*) FROM pragma_compile_options WHERE compile_options='ENABLE_FTS5'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap()
            > 0
    );
}

#[test]
fn future_schema_is_rejected_safely() {
    let path = DatabasePath::new("future");
    {
        let connection = Connection::open(&path).unwrap();
        connection.pragma_update(None, "user_version", 99).unwrap();
    }
    assert!(matches!(
        Library::open(&path),
        Err(StorageError::UnsupportedSchema(99))
    ));
}

#[test]
fn ingestion_is_transactional_idempotent_and_updates_existing_articles() {
    let path = DatabasePath::new("ingest");
    let mut library = Library::open(&path).unwrap();
    let first = library
        .ingest_document("https://json.example/feed.json", JSON, 100)
        .unwrap();
    assert_eq!((first.inserted, first.updated), (1, 0));
    let second = library
        .ingest_document("https://json.example/feed.json", JSON, 200)
        .unwrap();
    assert_eq!((second.inserted, second.updated), (0, 1));
    let updated = JSON.replace(
        "]}",
        r#",{"id":"json-2","url":"/two","title":"Second story","content_text":"Needle body"}]}"#,
    );
    let third = library
        .ingest_document("https://json.example/feed.json", &updated, 300)
        .unwrap();
    assert_eq!((third.inserted, third.updated), (1, 1));
    assert_eq!(library.stats().unwrap().articles, 2);
    let bad = format!(
        r#"{{"version":"https://jsonfeed.org/version/1.1","title":"Rollback Feed","items":[{{"id":"bad","title":"{}"}}]}}"#,
        "x".repeat(5_000)
    );
    assert!(
        library
            .ingest_document("https://rollback.example/feed", &bad, 400)
            .is_err()
    );
    assert_eq!(library.stats().unwrap().feeds, 1);
    library.integrity_check().unwrap();
}

#[test]
fn refresh_requires_an_existing_subscription_but_explicit_add_can_restore_it() {
    let path = DatabasePath::new("removed-feed");
    let mut ui = Library::open(&path).unwrap();
    let mut worker = Library::open(&path).unwrap();
    let url = "https://json.example/feed.json";
    let metadata = RefreshMetadata {
        attempted_at: 200,
        succeeded_at: Some(200),
        http_status: Some(200),
        etag: Some("second".into()),
        last_modified: None,
        failure_category: None,
        final_fetch_url: Some(url.into()),
    };
    ui.ingest_document(url, JSON, 100).unwrap();
    let feed = worker.feed(&feed_id(url)).unwrap();
    ui.remove_subscription(&feed.stable_id).unwrap();

    assert!(matches!(
        worker.refresh_fetched_document(&feed.normalized_url, url, JSON, &metadata),
        Err(StorageError::NotFound("feed"))
    ));
    assert_eq!(ui.stats().unwrap().feeds, 0);
    assert_eq!(ui.stats().unwrap().articles, 0);

    let added = worker
        .ingest_fetched_document(url, url, JSON, 200, Some(&metadata))
        .unwrap();
    assert_eq!(added.inserted, 1);
    assert_eq!(ui.feed(&feed.stable_id).unwrap().etag, metadata.etag);
    ui.integrity_check().unwrap();
}

#[test]
fn bleeping_identity_and_duplicate_subscription_are_constrained() {
    let path = DatabasePath::new("identity");
    let mut library = Library::open(&path).unwrap();
    let id = library
        .add_subscription(
            "https://www.bleepingcomputer.com/feed/",
            "BleepingComputer",
            FeedFormat::Rss,
            None,
            1,
        )
        .unwrap();
    assert_eq!(
        id,
        "feed:v1:c550f13a25b17b26fcdce9c39c9490ac5d66953e75b94abbea0413637e3ac4ff"
    );
    assert!(
        library
            .add_subscription(
                "https://www.bleepingcomputer.com/feed",
                "Duplicate",
                FeedFormat::Rss,
                None,
                2
            )
            .is_err()
    );
}

#[test]
fn folder_operations_preserve_and_unfile_feeds() {
    let path = DatabasePath::new("folders");
    let mut library = Library::open(&path).unwrap();
    let parent = library.create_folder("Technology", None, 1).unwrap();
    let child = library
        .create_folder("Security", Some(parent.id), 2)
        .unwrap();
    library.rename_folder(child.id, "Infosec", 3).unwrap();
    let feed = library
        .add_subscription(
            "https://example.com/feed",
            "Example",
            FeedFormat::Rss,
            None,
            4,
        )
        .unwrap();
    library.move_feed(&feed, Some(child.id), 5).unwrap();
    assert_eq!(library.list_feeds().unwrap()[0].folder_id, Some(child.id));
    library.delete_folder(child.id).unwrap();
    assert_eq!(library.list_feeds().unwrap()[0].folder_id, None);
    assert_eq!(library.list_folders().unwrap().len(), 1);
    library.integrity_check().unwrap();
}

#[test]
fn folder_ids_survive_deletion_reopen_and_nested_opml_import() {
    let path = DatabasePath::new("folder-sequence");
    let mut library = Library::open(&path).unwrap();
    let old = library.create_folder("News", None, 1).unwrap();
    library.delete_folder(old.id).unwrap();
    drop(library);

    let mut library = Library::open(&path).unwrap();
    let replacement = library.create_folder("News", None, 2).unwrap();
    assert!(replacement.id > old.id);
    assert_ne!(replacement.stable_id, old.stable_id);
    library.delete_folder(replacement.id).unwrap();
    assert_eq!(library.import_opml(OPML, 3).unwrap().folders_created, 2);
    let folders = library.list_folders().unwrap();
    assert!(folders.iter().all(|folder| folder.id > replacement.id));
    let child = folders
        .iter()
        .find(|folder| folder.parent_id.is_some())
        .unwrap();
    library.delete_folder(child.id).unwrap();
    drop(library);

    let mut library = Library::open(&path).unwrap();
    assert_eq!(library.import_opml(OPML, 4).unwrap().folders_created, 1);
    let restored = library.list_folders().unwrap();
    let new_child = restored
        .iter()
        .find(|folder| folder.parent_id.is_some())
        .unwrap();
    assert_eq!(new_child.parent_id, child.parent_id);
    assert!(new_child.id > child.id);
    assert_ne!(new_child.stable_id, child.stable_id);
    library.integrity_check().unwrap();
}

#[test]
fn read_and_star_are_independent_and_mark_all_is_set_based() {
    let path = DatabasePath::new("state");
    let mut library = Library::open(&path).unwrap();
    library
        .ingest_document("https://json.example/feed.json", JSON, 100)
        .unwrap();
    let article = library
        .article_page(ArticleScope::Library, 10, None)
        .unwrap()
        .items
        .remove(0);
    library
        .set_article_starred(&article.stable_id, true, 101)
        .unwrap();
    library
        .mark_article_read(&article.stable_id, true, 102)
        .unwrap();
    library
        .mark_article_read(&article.stable_id, false, 103)
        .unwrap();
    let full = library.full_article(&article.stable_id).unwrap();
    assert!(!full.is_read && full.is_starred);
    assert_eq!(
        library.mark_all_read(ArticleScope::Library, 104).unwrap(),
        1
    );
    assert_eq!(library.unread_count(ArticleScope::Library).unwrap(), 0);
    assert!(library.full_article(&article.stable_id).unwrap().is_starred);
    assert_eq!(library.unstar_all(105).unwrap(), 1);
    assert!(!library.full_article(&article.stable_id).unwrap().is_starred);
    assert_eq!(library.unstar_all(106).unwrap(), 0);
}

#[test]
fn panel_snapshot_tracks_edits_and_concurrent_read_changes() {
    let path = DatabasePath::new("panel");
    let mut library = Library::open(&path).unwrap();
    let folder = library.create_folder("News", None, 1).unwrap();
    let url = "https://json.example/feed.json";
    library.ingest_document(url, JSON, 2).unwrap();
    library
        .move_feed(&feed_id(url), Some(folder.id), 3)
        .unwrap();
    let panel = Library::open_read_only(&path).unwrap();
    let (total, rows) = panel.unread_snapshot(5).unwrap();
    assert_eq!(total, 1);
    assert_eq!(rows[0].folder_name, "News");
    library.rename_folder(folder.id, "Daily", 4).unwrap();
    assert_eq!(panel.unread_snapshot(5).unwrap().1[0].folder_name, "Daily");

    // All unread items are filed in the same folder. Catch mismatched
    // summaries while a second connection is changing their read status.
    let writer = Connection::open(&path).unwrap();
    let toggle = std::thread::spawn(move || {
        for _ in 0..128 {
            writer
                .execute("UPDATE articles SET is_read=1-is_read", [])
                .unwrap();
        }
    });
    for _ in 0..128 {
        let (total, rows) = panel.unread_snapshot(5).unwrap();
        assert_eq!(total, rows.iter().map(|row| row.unread).sum::<i64>());
    }
    toggle.join().unwrap();

    library.delete_folder(folder.id).unwrap();
    let (total, rows) = panel.unread_snapshot(5).unwrap();
    assert_eq!(total, 1);
    assert!(rows.is_empty());
}

#[test]
fn unread_counts_by_feed_include_zero_count_subscriptions() {
    let path = DatabasePath::new("feed-unread-counts");
    let mut library = Library::open(&path).unwrap();
    library
        .ingest_document("https://json.example/feed.json", JSON, 100)
        .unwrap();
    let empty_feed = library
        .add_subscription(
            "https://empty.example/feed.xml",
            "Empty",
            FeedFormat::Rss,
            None,
            101,
        )
        .unwrap();

    let counts = library.unread_counts_by_feed().unwrap();
    assert_eq!(counts.len(), 2);
    assert!(counts.contains(&(feed_id("https://json.example/feed.json"), 1)));
    assert!(counts.contains(&(empty_feed, 0)));
}

#[test]
fn article_order_uses_best_available_time_for_all_items() {
    let path = DatabasePath::new("date-order");
    let mut library = Library::open(&path).unwrap();
    let document = r#"{
        "version":"https://jsonfeed.org/version/1.1",
        "title":"Dates",
        "items":[
          {"id":"published","title":"Published","date_published":"2026-07-01T00:00:00Z"},
          {"id":"updated","title":"Updated","date_modified":"2026-08-01T00:00:00Z"},
          {"id":"undated","title":"Undated"}
        ]
    }"#;
    library
        .ingest_document("https://dates.example/feed.json", document, 2_000_000_000)
        .unwrap();

    let first = library
        .article_page(ArticleScope::Library, 1, None)
        .unwrap();
    assert_eq!(first.items[0].title, "Undated");
    let second = library
        .article_page(ArticleScope::Library, 1, first.next.as_ref())
        .unwrap();
    assert_eq!(second.items[0].title, "Updated");
    let third = library
        .article_page(ArticleScope::Library, 1, second.next.as_ref())
        .unwrap();
    assert_eq!(third.items[0].title, "Published");
}

#[test]
fn regular_refresh_skips_only_new_entries_older_than_the_retention_cutoff() {
    let path = DatabasePath::new("refresh-cutoff");
    let mut library = Library::open(&path).unwrap();
    let url = "https://archive.example/feed";
    let now = 946_684_800 + RETENTION_SECONDS; // Cutoff is 2000-01-01 00:00:00 UTC.
    let metadata = RefreshMetadata {
        attempted_at: now,
        succeeded_at: Some(now),
        http_status: Some(200),
        etag: None,
        last_modified: None,
        failure_category: None,
        final_fetch_url: Some(url.into()),
    };
    let saved = r#"{"version":"https://jsonfeed.org/version/1.1","title":"Archive","items":[
        {"id":"saved","title":"Saved","date_published":"1999-01-01T00:00:00Z"},
        {"id":"read","title":"Read","date_published":"1999-01-01T00:00:00Z"}
    ]}"#;
    // Explicit document imports still include historical entries.
    assert_eq!(
        library.ingest_document(url, saved, now).unwrap().inserted,
        2
    );
    let starred = library.search("Saved", 10).unwrap().remove(0).stable_id;
    let read = library.search("Read", 10).unwrap().remove(0).stable_id;
    library.set_article_starred(&starred, true, now).unwrap();
    library.mark_article_read(&read, true, now).unwrap();
    let response = r#"{"version":"https://jsonfeed.org/version/1.1","title":"Archive","items":[
        {"id":"saved","title":"Corrected","date_published":"1999-01-01T00:00:00Z"},
        {"id":"read","title":"Updated","date_published":"1999-01-01T00:00:00Z"},
        {"id":"expired","title":"Expired","date_published":"1999-12-31T23:59:59Z"},
        {"id":"boundary","title":"Boundary","date_published":"2000-01-01T00:00:00Z"},
        {"id":"undated","title":"Undated"}
    ]}"#;
    let stats = library
        .refresh_fetched_document(url, url, response, &metadata)
        .unwrap();
    assert_eq!((stats.inserted, stats.updated), (2, 2));
    assert!(library.search("Expired", 10).unwrap().is_empty());
    assert_eq!(library.stats().unwrap().unread, 3);
    let saved = library.full_article(&starred).unwrap();
    assert!(saved.is_starred);
    assert_eq!(saved.title, "Corrected");
    let opened = library.full_article(&read).unwrap();
    assert!(opened.is_read);
    assert_eq!(opened.title, "Updated");
    library.integrity_check().unwrap();
}

#[test]
fn retention_honors_boundary_fallback_star_and_fts_deletion() {
    let path = DatabasePath::new("retention");
    let mut library = Library::open(&path).unwrap();
    let base = 2_000_000_000;
    let document = r#"{"version":"https://jsonfeed.org/version/1.1","title":"Retention","items":[{"id":"old","title":"Old searchable","date_published":"2000-01-01T00:00:00Z"},{"id":"boundary","title":"Boundary"},{"id":"new","title":"New"}]}"#.to_owned();
    library
        .ingest_document(
            "https://retention.example/feed",
            &document,
            base - RETENTION_SECONDS,
        )
        .unwrap();
    let items = library
        .article_page(ArticleScope::Library, 10, None)
        .unwrap()
        .items;
    let old = items.iter().find(|v| v.title == "Old searchable").unwrap();
    library
        .set_article_starred(&old.stable_id, true, base)
        .unwrap();
    assert_eq!(
        library
            .cleanup_retention(base - RETENTION_SECONDS, 100)
            .unwrap(),
        0
    );
    library
        .set_article_starred(&old.stable_id, false, base)
        .unwrap();
    assert_eq!(
        library
            .cleanup_retention(base - RETENTION_SECONDS, 100)
            .unwrap(),
        1
    );
    assert!(library.search("Old searchable", 10).unwrap().is_empty());
    library.integrity_check().unwrap();
}

#[test]
fn search_is_safe_unicode_and_tracks_feed_rename() {
    let path = DatabasePath::new("search");
    let mut library = Library::open(&path).unwrap();
    library
        .ingest_document("https://json.example/feed.json", JSON, 100)
        .unwrap();
    let feed = feed_id("https://json.example/feed.json");
    assert_eq!(library.search("café", 10).unwrap().len(), 0);
    assert_eq!(library.search("JSON Story", 10).unwrap().len(), 1);
    assert!(library.search("\" OR NOT *", 10).is_ok());
    assert!(library.search("", 10).unwrap().is_empty());
    library
        .set_feed_custom_name(&feed, Some("Renamed Café"), 101)
        .unwrap();
    assert_eq!(library.search("Renamed Café", 10).unwrap().len(), 1);
    library.set_feed_custom_name(&feed, None, 102).unwrap();
    assert!(library.search("Renamed Café", 10).unwrap().is_empty());
}

#[test]
fn projections_paginate_without_loading_full_content() {
    let path = DatabasePath::new("projection");
    let mut library = Library::open(&path).unwrap();
    ingest_synthetic(&mut library, 25, 0);
    let first = library
        .article_page(ArticleScope::Library, 10, None)
        .unwrap();
    assert_eq!(first.items.len(), 10);
    let second = library
        .article_page(ArticleScope::Library, 10, first.next.as_ref())
        .unwrap();
    assert_eq!(second.items.len(), 10);
    assert!(first.items.iter().all(|item| {
        !second
            .items
            .iter()
            .any(|other| other.stable_id == item.stable_id)
    }));
    let full = library.full_article(&first.items[0].stable_id).unwrap();
    assert!(full.content.unwrap().contains("Offline body"));
}

#[test]
fn opml_import_export_and_repeat_are_transactional_and_equivalent() {
    let path = DatabasePath::new("opml");
    let mut library = Library::open(&path).unwrap();
    let first = library.import_opml(OPML, 100).unwrap();
    assert_eq!((first.feeds_added, first.folders_created), (3, 2));
    let second = library.import_opml(OPML, 200).unwrap();
    assert_eq!((second.feeds_added, second.duplicates), (0, 3));
    let exported = library
        .export_opml("Thu, 01 Jan 1970 00:00:00 +0000")
        .unwrap();
    let restored = opml::import(&exported).unwrap();
    assert_eq!(restored.feeds.len(), 3);
    assert_eq!(library.stats().unwrap().feeds, 3);
    library.integrity_check().unwrap();
    let before = library.stats().unwrap();
    assert!(
        library
            .import_opml(
                "<opml><body><outline type='rss' text='bad'/></body></opml>",
                300
            )
            .is_ok()
    );
    assert_eq!(library.stats().unwrap(), before);
}

#[test]
fn repeated_opml_import_repairs_fetch_url_without_duplicating_subscription() {
    let path = DatabasePath::new("opml-fetch-url");
    let mut library = Library::open(&path).unwrap();
    library
        .add_subscription(
            "https://feed.example/rss/home?rss=token",
            "Wire",
            FeedFormat::Rss,
            None,
            100,
        )
        .unwrap();
    let opml = r#"<opml version="2.0"><body><outline type="rss" text="Wire" xmlUrl="https://feed.example/rss/home/?rss=token"/></body></opml>"#;

    let result = library.import_opml(opml, 200).unwrap();
    assert_eq!((result.feeds_added, result.duplicates), (0, 1));
    let feeds = library.list_feeds().unwrap();
    assert_eq!(feeds.len(), 1);
    assert_eq!(
        feeds[0].fetch_url,
        "https://feed.example/rss/home/?rss=token"
    );
}

#[test]
fn deterministic_thousand_article_library_stays_consistent() {
    let path = DatabasePath::new("1000");
    let mut library = Library::open(&path).unwrap();
    ingest_synthetic(&mut library, 1_000, 0);
    assert_eq!(library.stats().unwrap().articles, 1_000);
    assert_eq!(
        library
            .article_page(ArticleScope::Library, 50, None)
            .unwrap()
            .items
            .len(),
        50
    );
    assert_eq!(library.unread_count(ArticleScope::Library).unwrap(), 1_000);
    assert_eq!(
        library.mark_all_read(ArticleScope::Library, 10).unwrap(),
        1_000
    );
    library.integrity_check().unwrap();
}

#[test]
#[ignore = "explicit scale validation; exercised by the Phase 3 benchmark run"]
fn deterministic_10k_50k_100k_scales() {
    for size in [10_000, 50_000, 100_000] {
        let path = DatabasePath::new(&size.to_string());
        let mut library = Library::open(&path).unwrap();
        ingest_synthetic(&mut library, size, 0);
        assert_eq!(library.stats().unwrap().articles, size as i64);
        library.integrity_check().unwrap();
    }
}

#[test]
fn continue_reading_orders_by_activity_and_filters_the_latest_position() {
    use feedlizard_storage::{ReadingPosition, ResumePoint};
    let path = DatabasePath::new("continue");
    let mut library = Library::open(&path).unwrap();
    ingest_synthetic(&mut library, 5, 0);
    let articles = library
        .article_page(ArticleScope::Library, 10, None)
        .unwrap()
        .items;
    let save = |i: usize, full, progress| {
        library
            .save_reading_position(
                &articles[i].stable_id,
                full,
                ReadingPosition {
                    progress,
                    ..Default::default()
                },
            )
            .unwrap()
    };
    save(0, false, 0.);
    save(1, false, 0.45);
    save(2, false, 0.999);
    save(3, false, 0.65);
    save(3, true, 1.);
    save(1, true, 0.35);
    save(1, false, 0.);
    let first = library
        .article_page(ArticleScope::Continue, 1, None)
        .unwrap();
    assert_eq!(first.items[0].stable_id, articles[1].stable_id);
    assert_eq!(
        first.items[0].resume,
        Some(ResumePoint {
            percent: 35,
            full_text: true
        })
    );
    let second = library
        .article_page(ArticleScope::Continue, 1, first.next.as_ref())
        .unwrap();
    assert_eq!(second.items[0].stable_id, articles[2].stable_id);
    assert_eq!(
        second.items[0].resume,
        Some(ResumePoint {
            percent: 99,
            full_text: false
        })
    );
    assert!(second.next.is_none());
    assert_eq!(library.unread_count(ArticleScope::Continue).unwrap(), 2);
    assert_eq!(
        library.mark_all_read(ArticleScope::Continue, 99).unwrap(),
        2
    );
    assert_eq!(library.unread_count(ArticleScope::Library).unwrap(), 3);
    drop(library);
    let reopened = Library::open(&path).unwrap();
    assert_eq!(
        reopened
            .article_page(ArticleScope::Continue, 10, None)
            .unwrap()
            .items
            .len(),
        2
    );
}

fn ingest_synthetic(library: &mut Library, total: usize, offset: usize) {
    for batch_start in (0..total).step_by(1_000) {
        let count = (total - batch_start).min(1_000);
        let items=(batch_start..batch_start+count).map(|index|{let id=offset+index;format!(r#"{{"id":"item-{id}","url":"https://scale.invalid/{id}","title":"Scale article {id}","summary":"Searchable café {id}","content_text":"Offline body {id}"}}"#)}).collect::<Vec<_>>().join(",");
        let document = format!(
            r#"{{"version":"https://jsonfeed.org/version/1.1","title":"Scale feed {}","items":[{items}]}}"#,
            batch_start / 1_000
        );
        library
            .ingest_document(
                &format!("https://scale.invalid/feed/{}", batch_start / 1_000),
                &document,
                1_000_000 + batch_start as i64,
            )
            .unwrap();
    }
}

#[test]
fn today_uses_half_open_local_bounds_for_paging_and_bulk_read() {
    let path = DatabasePath::new("today");
    let mut library = Library::open(&path).unwrap();
    ingest_synthetic(&mut library, 5, 0);
    let rows = library
        .article_page(ArticleScope::Library, 5, None)
        .unwrap()
        .items;
    let db = Connection::open(&path).unwrap();
    for (row, (published, updated)) in rows.iter().zip([
        (Some(99), Some(110)),
        (Some(100), None),
        (None, Some(199)),
        (Some(200), None),
        (None, None),
    ]) {
        db.execute(
            "UPDATE articles SET published_at=?1,updated_at=?2,inserted_at=105 WHERE stable_id=?3",
            rusqlite::params![published, updated, row.stable_id],
        )
        .unwrap();
    }
    let today = ArticleScope::Today {
        start: 100,
        end: 200,
    };
    let page = library.article_page(today, 2, None).unwrap();
    assert_eq!(
        page.items
            .iter()
            .map(|a| a.sort_timestamp)
            .collect::<Vec<_>>(),
        [199, 105]
    );
    let last = library.article_page(today, 2, page.next.as_ref()).unwrap();
    assert_eq!(last.items.len(), 1);
    assert_eq!(last.items[0].sort_timestamp, 100);
    assert_eq!(library.unread_count(today).unwrap(), 3);
    assert_eq!(library.mark_all_read(today, 300).unwrap(), 3);
    assert_eq!(library.unread_count(today).unwrap(), 0);
    assert_eq!(library.unread_count(ArticleScope::Library).unwrap(), 2);
}

#[test]
fn read_later_is_persistent_ordered_and_independent_of_stars() {
    let path = DatabasePath::new("later");
    let mut library = Library::open(&path).unwrap();
    ingest_synthetic(&mut library, 3, 0);
    let rows = library
        .article_page(ArticleScope::Library, 3, None)
        .unwrap()
        .items;
    let first = &rows[0].stable_id;
    let second = &rows[1].stable_id;
    let feed = &rows[0].feed_stable_id;
    let stale = library.set_read_later(first, true).unwrap().unwrap();
    library.set_read_later(second, true).unwrap();
    assert_eq!(library.set_read_later(first, true).unwrap(), None);
    let page = library.article_page(ArticleScope::Later, 1, None).unwrap();
    assert_eq!(page.items[0].stable_id, *second);
    assert_eq!(
        library
            .article_page(ArticleScope::Later, 1, page.next.as_ref())
            .unwrap()
            .items[0]
            .stable_id,
        *first
    );
    library.set_read_later(first, false).unwrap();
    let current = library.set_read_later(first, true).unwrap().unwrap();
    assert!(
        !library
            .store_offline(first, stale, b"late response")
            .unwrap()
    );
    assert_eq!(library.offline_document(first).unwrap(), None);
    assert!(
        !library
            .store_download_if_missing(first, stale, b"removed")
            .unwrap()
    );
    assert!(
        library
            .store_download_if_missing(first, current, b"first")
            .unwrap()
    );
    assert!(library.store_offline(first, current, b"extracted").unwrap());
    assert!(
        !library
            .store_download_if_missing(first, current, b"late")
            .unwrap()
    );
    drop(library);
    let mut library = Library::open(&path).unwrap();
    assert_eq!(library.stats().unwrap().read_later, 2);
    assert_eq!(library.stats().unwrap().starred, 0);
    assert_eq!(library.unread_count(ArticleScope::Later).unwrap(), 2);
    assert_eq!(library.mark_all_read(ArticleScope::Later, 1234).unwrap(), 2);
    assert_eq!(library.unread_count(ArticleScope::Library).unwrap(), 1);
    assert_eq!(library.full_article(first).unwrap().later_id, Some(current));
    assert!(library.full_article(second).unwrap().later_id.is_some());
    assert_eq!(
        library.offline_document(first).unwrap().unwrap(),
        b"extracted"
    );
    assert_eq!(library.cleanup_feed_retention(feed, i64::MAX).unwrap(), 1);
    assert_eq!(library.cleanup_retention(i64::MAX, 100).unwrap(), 0);
    assert_eq!(
        library
            .search("Searchable", 10)
            .unwrap()
            .iter()
            .filter(|a| a.later == Some(true))
            .count(),
        1
    );
    library.set_read_later(first, false).unwrap();
    assert!(library.offline_document(first).unwrap().is_none());
    assert_eq!(library.cleanup_retention(i64::MAX, 100).unwrap(), 1);
    library.remove_subscription(feed).unwrap();
    assert_eq!(library.stats().unwrap().read_later, 0);
}

#[test]
fn saved_filters_compose_across_pages_and_limit_bulk_actions() {
    use feedlizard_storage::{ArticleFilter, SmartFolder};
    let path = DatabasePath::new("smart");
    let mut library = Library::open(&path).unwrap();
    ingest_synthetic(&mut library, 210, 0);
    let rows = library
        .article_page(ArticleScope::Library, 200, None)
        .unwrap()
        .items;
    let source = library.create_folder("Technology", None, 100).unwrap();
    library
        .move_feed(&rows[0].feed_stable_id, Some(source.id), 100)
        .unwrap();
    let mut entry = SmartFolder {
        name: "Weekend reads".into(),
        filter: ArticleFilter {
            terms: "searchable CAFÉ".into(),
            folder_id: Some(source.stable_id.clone()),
            unread: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let key = library.save_smart_folder(&entry).unwrap();
    assert!(library.save_smart_folder(&entry).is_err());
    entry.id = Some(key);
    let scope = ArticleScope::Filtered(&entry.filter);
    assert_eq!(library.unread_count(scope).unwrap(), 210);
    let page = library.article_page(scope, 100, None).unwrap();
    let more = library
        .article_page(scope, 100, page.next.as_ref())
        .unwrap();
    assert_eq!(more.items[0].stable_id, rows[100].stable_id);
    assert_eq!(
        library
            .article_page(scope, 100, more.next.as_ref())
            .unwrap()
            .items
            .len(),
        10
    );
    library.rename_folder(source.id, "Systems", 200).unwrap();
    library
        .set_article_starred(&rows[2].stable_id, true, 201)
        .unwrap();
    for i in [2, 3] {
        library.set_read_later(&rows[i].stable_id, true).unwrap();
    }
    entry.filter.starred = true;
    entry.filter.later = true;
    assert_eq!(library.save_smart_folder(&entry).unwrap(), key);
    drop(library);
    let mut library = Library::open(&path).unwrap();
    assert_eq!(library.smart_folders().unwrap(), vec![entry.clone()]);
    let scope = ArticleScope::Filtered(&entry.filter);
    assert_eq!(library.unread_count(scope).unwrap(), 1);
    assert_eq!(
        library.article_page(scope, 100, None).unwrap().items[0].stable_id,
        rows[2].stable_id
    );
    assert_eq!(library.mark_all_read(scope, 220).unwrap(), 1);
    assert_eq!(library.unread_count(scope).unwrap(), 0);
    assert_eq!(library.unread_count(ArticleScope::Library).unwrap(), 209);
    library.delete_folder(source.id).unwrap();
    entry.filter.starred = false;
    entry.filter.later = false;
    let missing = ArticleScope::Filtered(&entry.filter);
    assert_eq!(library.unread_count(missing).unwrap(), 0);
    assert_eq!(library.mark_all_read(missing, 225).unwrap(), 0);
    library.delete_smart_folder(key).unwrap();
    assert!(library.smart_folders().unwrap().is_empty());
    assert!(library.save_smart_folder(&entry).is_err());
    assert_eq!(library.stats().unwrap().articles, 210);
    assert_eq!(library.stats().unwrap().read_later, 2);
}

#[test]
fn smart_filter_uses_current_dates_and_new_arrivals_without_recreating_it() {
    use feedlizard_storage::ArticleFilter;
    let mut library = Library::open(":memory:").unwrap();
    ingest_synthetic(&mut library, 3, 0);
    let mut filter = ArticleFilter {
        days: 7,
        terms: "article".into(),
        ..Default::default()
    };
    let scope = ArticleScope::Filtered(&filter);
    assert_eq!(library.unread_count(scope).unwrap(), 0);
    let now = jiff::Timestamp::now().as_second();
    library.ingest_document("https://today.example/rss",r#"<rss version="2.0"><channel><title>Today</title><item><title>New article</title><guid>new</guid></item></channel></rss>"#,now).unwrap();
    assert_eq!(library.unread_count(scope).unwrap(), 1);
    let feed = library.article_page(scope, 10, None).unwrap().items[0]
        .feed_stable_id
        .clone();
    filter.feed_id = Some(feed);
    filter.days = 0;
    assert_eq!(
        library
            .unread_count(ArticleScope::Filtered(&filter))
            .unwrap(),
        1
    );
    filter.terms = "article OR wildcard".into();
    assert_eq!(
        library
            .unread_count(ArticleScope::Filtered(&filter))
            .unwrap(),
        0
    );
    assert!(
        library
            .mark_all_read(ArticleScope::Filtered(&ArticleFilter::default()), now)
            .is_err()
    );
    assert_eq!(library.unread_count(ArticleScope::Library).unwrap(), 4);
}

#[test]
fn ranked_search_keeps_ties_and_reading_state_across_page_boundaries() {
    use feedlizard_storage::{ReadingPosition, ResumePoint};
    let mut db = Library::open(":memory:").unwrap();
    ingest_synthetic(&mut db, 8, 0);
    let articles = db
        .article_page(ArticleScope::Library, 8, None)
        .unwrap()
        .items;
    // All eight stories have the same score, date and insertion time.
    let saved = &articles[3].stable_id;
    db.set_read_later(saved, true).unwrap();
    db.save_reading_position(
        saved,
        true,
        ReadingPosition {
            progress: 0.6,
            ..Default::default()
        },
    )
    .unwrap();
    let first = db.search_page("cafe", 3, None).unwrap();
    assert_eq!(first.items, articles[..3]);
    let second = db.search_page("cafe", 3, first.next.as_ref()).unwrap();
    assert_eq!(&second.items[0].stable_id, saved);
    assert_eq!(second.items[0].later, Some(false));
    assert_eq!(
        second.items[0].resume,
        Some(ResumePoint {
            percent: 60,
            full_text: true
        })
    );
    assert_eq!(second.items[1..], articles[4..6]);
    let last = db.search_page("cafe", 3, second.next.as_ref()).unwrap();
    assert_eq!(last.items, articles[6..]);
    assert!(last.next.is_none());
}

#[test]
fn ranked_search_can_exhaust_many_pages_and_history_tracks_only_opened_stories() {
    let mut db = Library::open(":memory:").unwrap();
    ingest_synthetic(&mut db, 315, 0);
    let mut ids = Vec::new();
    let mut after = None;
    loop {
        let page = db.search_page("Searchable", 100, after.as_ref()).unwrap();
        ids.extend(page.items.into_iter().map(|i| i.stable_id));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(ids.len(), 315);
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        315
    );
    for i in [0, 1, 0] {
        db.record_visit(&ids[i], "place").unwrap();
    }
    let visits = db.article_page(ArticleScope::History, 5, None).unwrap();
    assert_eq!(visits.items.len(), 2);
    assert_eq!(visits.items[0].stable_id, ids[0]);
    assert_eq!(db.unread_count(ArticleScope::History).unwrap(), 2);
    db.clear_history().unwrap();
    assert!(db.setting("session").unwrap().is_none());
    assert_eq!(db.unread_count(ArticleScope::History).unwrap(), 0);
    assert_eq!(db.stats().unwrap().articles, 315);
}
