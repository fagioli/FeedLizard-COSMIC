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
