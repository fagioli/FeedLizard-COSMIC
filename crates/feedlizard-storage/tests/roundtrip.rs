use feedlizard_core::{identity::feed_id, parser::FeedFormat};
use feedlizard_storage::{Library, RefreshMetadata};

const URL: &str = "https://example.org/stories";

fn db() -> Library {
    Library::open(":memory:").unwrap()
}

fn xml(body: &str) -> String {
    format!(
        "<rss version='2.0'><channel><title>Example</title><item><guid>story123</guid><title>My post</title>{body}</item></channel></rss>"
    )
}

fn refresh(library: &mut Library, t: i64, doc: &str) {
    let meta = RefreshMetadata {
        attempted_at: t,
        succeeded_at: Some(t),
        http_status: Some(200),
        etag: None,
        last_modified: None,
        failure_category: None,
        final_fetch_url: Some(URL.into()),
    };
    library
        .refresh_fetched_document(URL, URL, doc, &meta)
        .unwrap();
}

#[test]
fn updated_description_never_displaces_a_complete_body() {
    let mut library = db();
    let html = xml("<description><![CDATA[<p>First</p><p>Second</p>]]></description>");
    library.ingest_document(URL, &html, 100).unwrap();
    let row = library.search("Second", 10).unwrap().pop().unwrap();
    assert_eq!(row.summary.as_deref(), Some("First Second"));
    refresh(&mut library, 101, &xml(""));
    let body = |db: &Library| db.full_article(&row.stable_id).unwrap().content;
    assert_eq!(body(&library).as_deref(), Some("<p>First</p><p>Second</p>"));
    refresh(
        &mut library,
        102,
        &xml("<description>Replacement</description>"),
    );
    assert!(body(&library).is_none());
    refresh(
        &mut library,
        103,
        &xml("<content><![CDATA[<p>Complete</p>]]></content>"),
    );
    refresh(&mut library, 104, &html);
    assert_eq!(body(&library).as_deref(), Some("<p>Complete</p>"));
}

#[test]
fn saved_body_remains_searchable_after_summary_omitted() {
    let mut library = db();
    library
        .ingest_document(URL, &xml("<description>pelican</description>"), 100)
        .unwrap();
    let row = library.search("pelican", 10).unwrap().pop().unwrap();
    refresh(&mut library, 101, &xml(""));
    let saved = library.full_article(&row.stable_id).unwrap();
    assert_eq!(saved.summary.as_deref(), Some("pelican"));
    assert_eq!(
        library.search("pelican", 10).unwrap().len(),
        1,
        "stored summary disappeared from search"
    );
}

#[test]
fn folder_changes_cannot_create_indistinguishable_opml_paths() {
    let mut library = db();
    let root = library.create_folder("Local", None, 1).unwrap();
    let other = library.create_folder("World", None, 1).unwrap();
    library.rename_folder(root.id, "LOCAL", 2).unwrap();
    assert!(library.rename_folder(other.id, "local", 3).is_err());
    let child = library.create_folder("Local", Some(other.id), 4).unwrap();
    assert!(library.delete_folder(other.id).is_err());
    assert_eq!(library.list_folders().unwrap().len(), 3);
    library.rename_folder(child.id, "Regional", 5).unwrap();
    library.delete_folder(other.id).unwrap();
    assert!(
        library
            .list_folders()
            .unwrap()
            .iter()
            .all(|f| f.parent_id.is_none())
    );
}

#[test]
fn restoring_alias_and_then_resetting_name_shows_publisher_name() {
    let mut library = db();
    library
        .add_subscription(URL, "Publisher", FeedFormat::Rss, None, 1)
        .unwrap();
    library
        .set_feed_custom_name(&feed_id(URL), Some("My Name"), 2)
        .unwrap();
    let mut copy = db();
    copy.import_opml(&library.export_opml_now().unwrap(), 3)
        .unwrap();
    assert_eq!(copy.feed(&feed_id(URL)).unwrap().display_name, "My Name");
    copy.set_feed_custom_name(&feed_id(URL), None, 4).unwrap();
    assert_eq!(copy.feed(&feed_id(URL)).unwrap().display_name, "Publisher");
}

#[test]
fn repeated_toggles_use_the_last_committed_state() {
    let mut library = db();
    library.ingest_document(URL, &xml(""), 1).unwrap();
    let id = library.search("post", 1).unwrap().pop().unwrap().stable_id;
    for expected in [true, false] {
        assert_eq!(library.toggle_article_starred(&id, 2).unwrap(), expected);
        assert_eq!(library.toggle_article_read(&id, 2).unwrap(), expected);
    }
    let saved = library.full_article(&id).unwrap();
    assert!(!saved.is_starred && !saved.is_read);
}

#[test]
fn successful_export_can_be_read_by_the_same_app() {
    let mut library = db();
    let long = "A".repeat(440);
    let mut opml = String::from("<opml><body>");
    for i in 0..4800 {
        opml.push_str(&format!("<outline text='{long}' xmlUrl='{URL}/{i}'/>"));
    }
    opml.push_str("</body></opml>");
    assert_eq!(library.import_opml(&opml, 1).unwrap().feeds_added, 4800);
    let out = library.export_opml_now().unwrap();
    assert_eq!(db().import_opml(&out, 2).unwrap().feeds_added, 4800);
    // Combining two imports can still exceed the single-file limit.
    library
        .import_opml(&opml.replace("/stories/", "/more/"), 3)
        .unwrap();
    assert!(library.export_opml_now().is_err());
}

#[test]
fn unicode_folder_and_feed_names_round_trip_at_the_character_limit() {
    let mut library = db();
    let folder = library.create_folder(&"新".repeat(500), None, 1).unwrap();
    let id = library
        .add_subscription(URL, &"é".repeat(1000), FeedFormat::Rss, None, 1)
        .unwrap();
    library.move_feed(&id, Some(folder.id), 1).unwrap();
    library
        .set_feed_custom_name(&id, Some(&"📚".repeat(1000)), 2)
        .unwrap();
    let mut restored = db();
    restored
        .restore_opml(&library.export_opml_now().unwrap(), 3)
        .unwrap();
    assert_eq!(restored.list_folders().unwrap()[0].name, folder.name);
    assert_eq!(restored.feed(&id).unwrap().display_name, "📚".repeat(1000));
}

#[test]
fn opml_sidebar_label_survives_refresh_and_can_be_reset() {
    let mut library = db();
    let input = format!(
        "<opml><body><outline title='Microsoft' text='Microsoft' xmlUrl='{URL}'/></body></opml>"
    );
    library.import_opml(&input, 1).unwrap();
    refresh(&mut library, 2, &xml("").replace("Example", "Source"));
    let id = feed_id(URL);
    let feed = library.feed(&id).unwrap();
    assert_eq!(feed.display_name, "Microsoft");
    assert_eq!(feed.publisher_name, "Source");
    library.set_feed_custom_name(&id, None, 3).unwrap();
    assert_eq!(library.feed(&id).unwrap().display_name, "Source");
}

#[test]
fn keep_saved_when_unsubscribing_from_the_last_feed() {
    use feedlizard_storage::ArticleScope;
    let mut lib = db();
    let doc=xml("<link>https://example.org/1</link>").replace("</channel>","<item><title>Star</title><guid>second</guid></item><item><title>Drop</title><guid>third</guid></item></channel>");
    lib.ingest_document(URL, &doc, 100).unwrap();
    let feed = feed_id(URL);
    let morning = ArticleScope::Morning {
        start: 90,
        end: 110,
    };
    assert!(
        lib.article_page(morning, 20, None)
            .unwrap()
            .items
            .is_empty()
    );
    lib.favorite(&feed, true, true).unwrap();
    assert_eq!(lib.article_page(morning, 20, None).unwrap().items.len(), 3);
    let id = lib.search("post", 1).unwrap()[0].stable_id.clone();
    let starred = lib.search("Star", 1).unwrap()[0].stable_id.clone();
    let generation = lib.set_read_later(&id, true).unwrap().unwrap();
    assert_eq!(lib.offline_queue(0, 100).unwrap()[0].0, generation);
    lib.failed_download(generation, 100).unwrap();
    assert_eq!(lib.offline_queue(0, 100).unwrap().len(), 1);
    lib.failed_download(generation, 101).unwrap();
    assert!(lib.offline_queue(0, 102).unwrap().is_empty());
    assert_eq!(lib.offline_queue(0, 462).unwrap().len(), 1);
    lib.store_offline(&id, generation, b"offline").unwrap();
    assert!(lib.offline_queue(0, 100).unwrap().is_empty());
    lib.set_article_starred(&starred, true, 101).unwrap();
    lib.unsubscribe_preserving_saved(&feed).unwrap();
    assert!(lib.list_feeds().unwrap().is_empty());
    assert_eq!(lib.stats().unwrap().articles, 2);
    assert!(lib.search("Drop", 1).unwrap().is_empty());
    assert_eq!(lib.offline_document(&id).unwrap().unwrap(), b"offline");
    assert!(lib.full_article(&starred).unwrap().is_starred);
    assert!(!lib.export_opml_now().unwrap().contains(URL));
    lib.integrity_check().unwrap();
    lib.ingest_document(URL, &doc, 111).unwrap();
    assert_eq!(lib.list_feeds().unwrap().len(), 1);
    assert!(lib.full_article(&starred).unwrap().is_starred);
    assert_eq!(lib.stats().unwrap().articles, 3);
}

#[test]
fn undo_restores_exact_read_set_and_cached_bookmark_in_new_generation() {
    let mut lib = db();
    lib.ingest_document(URL, &xml(""), 100).unwrap();
    let id = lib.search("post", 1).unwrap()[0].stable_id.clone();
    let seq = lib.begin_undo().unwrap();
    lib.mark_all_read(feedlizard_storage::ArticleScope::Unread, 101)
        .unwrap();
    assert!(lib.finish_undo(seq).unwrap());
    assert!(lib.full_article(&id).unwrap().is_read);
    lib.set_article_starred(&id, true, 102).unwrap();
    lib.undo(seq, 102).unwrap();
    assert!(lib.full_article(&id).unwrap().is_starred);
    assert!(!lib.full_article(&id).unwrap().is_read);
    let generation = lib.set_read_later(&id, true).unwrap().unwrap();
    lib.store_offline(&id, generation, b"offline").unwrap();
    let seq = lib.begin_undo().unwrap();
    lib.set_read_later(&id, false).unwrap();
    assert!(lib.finish_undo(seq).unwrap());
    lib.undo(seq, 103).unwrap();
    assert_ne!(lib.full_article(&id).unwrap().later_id, Some(generation));
    assert!(!lib.store_offline(&id, generation, b"stale").unwrap());
    assert_eq!(lib.offline_document(&id).unwrap().unwrap(), b"offline");
}

#[test]
fn snapshot_preserves_search_and_history_without_replacing_files() {
    let mut db = db();
    db.ingest_document(URL, &xml(""), 100).unwrap();
    let id = db.search("post", 1).unwrap()[0].stable_id.clone();
    db.mark_article_read(&id, true, 101).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("backup.feedlizard");
    db.snapshot(&path, "{}").unwrap();
    db.mark_article_read(&id, false, 102).unwrap();
    assert!(db.snapshot(&path, "other").is_err());
    let restored = Library::open_read_only(path).unwrap();
    restored.integrity_check().unwrap();
    assert_eq!(restored.setting("preferences").unwrap().unwrap(), "{}");
    assert!(!restored.search("post", 1).unwrap()[0].is_unread);
}

#[test]
fn sync_merges_independent_fields_and_skips_older_state() {
    let mut first = db();
    let mut second = db();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    for library in [&mut first, &mut second] {
        library.ingest_document(URL, &xml(""), now).unwrap();
    }
    let id = first.search("post", 1).unwrap()[0].stable_id.clone();
    first.mark_article_read(&id, true, now).unwrap();
    first
        .save_reading_position(
            &id,
            true,
            feedlizard_storage::ReadingPosition {
                progress: 0.46,
                paged: true,
                anchor: Some(120),
            },
        )
        .unwrap();
    second.set_article_starred(&id, true, now).unwrap();
    let changes = first.recent_changes().unwrap();
    assert_eq!(second.apply_changes(&changes, now).unwrap(), 1);
    let article = second.full_article(&id).unwrap();
    assert!(article.is_starred && article.is_read);
    let pos = second.reading_position(&id, true).unwrap().unwrap();
    assert_eq!(pos.progress, 0.46);
    assert_eq!(pos.anchor, None);
    assert_eq!(
        first
            .apply_changes(&second.recent_changes().unwrap(), now)
            .unwrap(),
        1
    );
    assert!(first.full_article(&id).unwrap().is_starred);
    assert_eq!(second.apply_changes(&changes, now).unwrap(), 0);
    second.mark_article_read(&id, false, now).unwrap();
    assert_eq!(second.apply_changes(&changes, now).unwrap(), 0);
    assert!(!second.full_article(&id).unwrap().is_read);
    assert_eq!(
        first
            .apply_changes(&second.recent_changes().unwrap(), now)
            .unwrap(),
        1
    );
    assert!(!first.full_article(&id).unwrap().is_read);
}
