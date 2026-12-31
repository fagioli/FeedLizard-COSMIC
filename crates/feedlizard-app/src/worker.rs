use feedlizard_storage::{
    ArticleListItem, ArticleScope, FeedRecord, FolderRecord, FullArticle, Library, LibraryStats,
    PageCursor, ReadingPosition,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};
use tokio::sync::mpsc as mailbox;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnedScope {
    Library,
    Unread,
    Starred,
    Continue,
    History,
    Today,
    Morning,
    Later,
    Filtered(Box<feedlizard_storage::SmartFolder>),
    Feed(String),
    Folder(i64),
}

fn day_window(now: &jiff::ZonedDateTime) -> Result<ArticleScope<'static>, jiff::Error> {
    Ok(ArticleScope::Today {
        start: now.start_of_day()?.timestamp().as_second(),
        end: now.tomorrow()?.start_of_day()?.timestamp().as_second(),
    })
}

impl OwnedScope {
    pub fn tracks_day(&self) -> bool {
        matches!(self, Self::Today | Self::Morning)
            || matches!(self,Self::Filtered(s) if s.filter.days>0)
    }

    fn borrowed(&self) -> Result<ArticleScope<'_>, String> {
        Ok(match self {
            Self::Library => ArticleScope::Library,
            Self::Unread => ArticleScope::Unread,
            Self::Starred => ArticleScope::Starred,
            Self::Continue => ArticleScope::Continue,
            Self::History => ArticleScope::History,
            Self::Feed(id) => ArticleScope::Feed(id),
            Self::Morning => {
                let ArticleScope::Today { start, end } =
                    day_window(&jiff::ZonedDateTime::now()).map_err(|e| e.to_string())?
                else {
                    unreachable!()
                };
                ArticleScope::Morning { start, end }
            }
            Self::Today => day_window(&jiff::ZonedDateTime::now()).map_err(|e| e.to_string())?,
            Self::Later => ArticleScope::Later,
            Self::Filtered(s) => ArticleScope::Filtered(&s.filter),
            Self::Folder(id) => ArticleScope::Folder(*id),
        })
    }
}

#[derive(Debug)]
pub enum Command {
    Undo(i64),
    Archive(String),
    Favorite(String, bool, bool),
    Snapshot(PathBuf, String),
    RetryOffline(i64),
    DownloadFailed(i64),
    LoadNavigation,
    LoadArticles {
        scope: OwnedScope,
        query: String,
        serial: u64,
        after: Option<PageCursor>,
    },
    Visit(String, String),
    Session(String),
    RestoreSession,
    ClearHistory,
    OpenArticle(String),
    SavePosition {
        id: String,
        full_text: bool,
        position: ReadingPosition,
    },
    RefreshArticleState(String),
    Opened(String),
    ToggleRead(String),
    ToggleStar(String),
    SetLater {
        id: String,
        save: bool,
    },
    StoreOffline {
        background: bool,
        id: String,
        generation: i64,
        document: feedlizard_reader::Document,
    },
    SetRead {
        id: String,
        read: bool,
    },
    SetStarred {
        id: String,
        starred: bool,
    },
    UnstarAll,
    MarkAllRead(OwnedScope),
    OpenFile(PathBuf),
    ImportFeedDocument {
        url: String,
        document: String,
    },
    ImportOpml(PathBuf),
    ExportOpml(PathBuf),
    CreateFolder(String),
    SaveSmart(Box<feedlizard_storage::SmartFolder>),
    DeleteSmart(i64),
    RenameFolder {
        id: i64,
        name: String,
    },
    DeleteFolder(i64),
    RenameFeed {
        id: String,
        name: Option<String>,
    },
    RemoveFeed(String),
    MoveFeed {
        id: String,
        folder_id: Option<i64>,
    },
}

#[derive(Debug)]
pub enum Event {
    SmartSaved(Box<feedlizard_storage::SmartFolder>),
    Retry(Vec<(i64, String, String)>),
    UndoAvailable(i64, bool),
    Navigation {
        smart: Vec<feedlizard_storage::SmartFolder>,
        feeds: Vec<FeedRecord>,
        folders: Vec<FolderRecord>,
        unread_by_feed: Vec<(String, i64)>,
        stats: LibraryStats,
    },
    Session(Option<String>),
    ClearedHistory,
    Articles {
        serial: u64,
        scope: OwnedScope,
        items: Vec<ArticleListItem>,
        next: Option<PageCursor>,
        append: bool,
    },
    PageFailed(OwnedScope, u64, String),
    Article {
        article: Box<FullArticle>,
        feed: Option<ReadingPosition>,
        full: Option<ReadingPosition>,
        cached: Option<feedlizard_reader::Document>,
    },
    Done,
    LaterChanged {
        id: String,
        generation: Option<i64>,
        url: Option<String>,
    },
    OfflineReady {
        id: String,
        document: feedlizard_reader::Document,
    },
    ArticleState(Box<FullArticle>),
    ReadChanged {
        id: String,
        read: bool,
    },
    StarredChanged {
        id: String,
        starred: bool,
    },
    MissingFeedUrl {
        document: String,
    },
    FeedRemoved,
    MutationComplete,
    Notice(String),
    Error(String),
}

// The reader owns the only command sender. Its drop closes the queue so
// commands already accepted by the storage thread can finish in order.
pub struct Worker {
    sender: Option<Sender<Command>>,
    closing: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Worker {
    pub fn start(database_path: PathBuf) -> (Self, mailbox::UnboundedReceiver<Event>) {
        let (command_sender, command_receiver) = mpsc::channel();
        let (event_sender, event_receiver) = mailbox::unbounded_channel();
        let closing = Arc::new(AtomicBool::new(false));
        let stop = closing.clone();
        let startup_errors = event_sender.clone();
        let thread = thread::Builder::new()
            .name("feedlizard-storage".into())
            .spawn(move || run(database_path, command_receiver, event_sender, stop))
            .map_err(|error| {
                let _ = startup_errors.send(Event::Error(format!(
                    "Could not start the storage worker. {error}"
                )));
            })
            .ok();
        (
            Self {
                sender: Some(command_sender),
                closing,
                thread,
            },
            event_receiver,
        )
    }

    pub fn send(&self, command: Command) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(command);
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.closing.store(true, Ordering::Release);
        drop(self.sender.take());
        // A query or a lock wait must never cost a later queued mutation.
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            eprintln!("FeedLizard storage worker stopped unexpectedly.");
        }
    }
}

fn read_document(path: &std::path::Path) -> Result<String, String> {
    use std::io::Read;
    let limit = feedlizard_core::parser::MAX_DOCUMENT_BYTES;
    if !path.is_file() {
        return Err(format!(
            "Choose a regular file to import. {}",
            path.display()
        ));
    }
    let mut document = String::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(limit as u64 + 1).read_to_string(&mut document))
        .map_err(|error| format!("Could not open {}. {error}", path.display()))?;
    if document.len() > limit {
        return Err("Subscription file exceeds the 4 MiB limit".into());
    }
    Ok(document)
}

fn run(
    database_path: PathBuf,
    commands: Receiver<Command>,
    events: mailbox::UnboundedSender<Event>,
    closing: Arc<AtomicBool>,
) {
    let mut library = match Library::open(database_path) {
        Ok(library) => library,
        Err(error) => {
            let _ = events.send(Event::Error(error.to_string()));
            return;
        }
    };
    let mut pending = None;
    while let Some(mut command) = pending.take().or_else(|| commands.recv().ok()) {
        if closing.load(Ordering::Acquire)
            && matches!(
                command,
                Command::LoadNavigation
                    | Command::LoadArticles { .. }
                    | Command::RestoreSession
                    | Command::OpenArticle(_)
                    | Command::RefreshArticleState(_)
            )
        {
            continue;
        }
        // Combine frequent scroll callbacks, flushing on idle, a different
        // action, channel close, or at least twice a second while moving.
        if let Command::SavePosition {
            id,
            full_text,
            position,
        } = &mut command
            && !position.paged
        {
            let start = std::time::Instant::now();
            while start.elapsed() < Duration::from_millis(450) {
                match commands.recv_timeout(Duration::from_millis(50)) {
                    Ok(Command::SavePosition {
                        id: next,
                        full_text: source,
                        position: pos,
                    }) if *id == next && *full_text == source && !pos.paged => *position = pos,
                    Ok(other) => {
                        pending = Some(other);
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        let removal = matches!(command, Command::SetLater { save: false, .. });
        let undo = if removal
            || matches!(
                command,
                Command::ToggleRead(_)
                    | Command::MarkAllRead(_)
                    | Command::SetRead { read: true, .. }
            ) {
            library.begin_undo().ok()
        } else {
            None
        };
        let result = handle(&mut library, command);
        let undo = undo.filter(|seq| library.finish_undo(*seq).unwrap_or(false));
        match result {
            Ok(event) => {
                let _ = events.send(event);
                if let Some(seq) = undo {
                    let _ = events.send(Event::UndoAvailable(seq, removal));
                }
            }
            Err(error) => {
                let _ = events.send(Event::Error(error));
            }
        }
    }
}

fn handle(library: &mut Library, command: Command) -> Result<Event, String> {
    match command {
        Command::Undo(seq) => {
            library.undo(seq, unix_now()).map_err(|e| e.to_string())?;
            Ok(Event::MutationComplete)
        }
        Command::Favorite(id, on, notify) => {
            library
                .favorite(&id, on, notify)
                .map_err(|e| e.to_string())?;
            Ok(Event::MutationComplete)
        }
        Command::Snapshot(path, prefs) => {
            library.snapshot(&path, &prefs).map_err(|e| e.to_string())?;
            Ok(Event::Notice("Library backup saved".into()))
        }
        Command::DownloadFailed(generation) => library
            .failed_download(generation, unix_now())
            .map(|_| Event::Done)
            .map_err(|e| e.to_string()),
        Command::RetryOffline(after) => library
            .offline_queue(after, unix_now())
            .map(Event::Retry)
            .map_err(|e| e.to_string()),
        Command::Archive(id) => {
            library
                .unsubscribe_preserving_saved(&id)
                .map_err(|e| e.to_string())?;
            Ok(Event::FeedRemoved)
        }
        Command::SaveSmart(mut folder) => {
            folder.id = Some(
                library
                    .save_smart_folder(&folder)
                    .map_err(|e| e.to_string())?,
            );
            Ok(Event::SmartSaved(folder))
        }
        Command::DeleteSmart(id) => {
            library.delete_smart_folder(id).map_err(|e| e.to_string())?;
            Ok(Event::Notice("Smart folder deleted".into()))
        }
        Command::LoadNavigation => Ok(Event::Navigation {
            smart: library.smart_folders().map_err(|e| e.to_string())?,
            feeds: library.list_feeds().map_err(|error| error.to_string())?,
            folders: library.list_folders().map_err(|error| error.to_string())?,
            unread_by_feed: library
                .unread_counts_by_feed()
                .map_err(|error| error.to_string())?,
            stats: library.stats().map_err(|error| error.to_string())?,
        }),
        Command::Visit(id, state) => {
            library
                .record_visit(&id, &state)
                .map_err(|e| e.to_string())?;
            Ok(Event::Done)
        }
        Command::Session(state) => {
            library
                .set_setting("session", &state)
                .map_err(|e| e.to_string())?;
            Ok(Event::Done)
        }
        Command::RestoreSession => {
            let saved = library.setting("session").map_err(|e| e.to_string())?;
            let state = saved.and_then(|raw| {
                let mut json = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
                if let Some(id) = json["article"].as_str()
                    && library.full_article(id).is_err()
                {
                    json["article"] = serde_json::Value::Null;
                }
                Some(json.to_string())
            });
            Ok(Event::Session(state))
        }
        Command::ClearHistory => {
            library.clear_history().map_err(|e| e.to_string())?;
            Ok(Event::ClearedHistory)
        }
        Command::LoadArticles {
            scope,
            query,
            serial,
            after,
        } => {
            let result = if query.is_empty() {
                scope.borrowed().and_then(|view| {
                    library
                        .article_page(view, 100, after.as_ref())
                        .map_err(|e| e.to_string())
                })
            } else {
                library
                    .search_page(&query, 100, after.as_ref())
                    .map_err(|e| e.to_string())
            };
            match result {
                Ok(page) => Ok(Event::Articles {
                    scope,
                    serial,
                    items: page.items,
                    next: page.next,
                    append: after.is_some(),
                }),
                Err(error) => Ok(Event::PageFailed(scope, serial, error)),
            }
        }
        Command::RefreshArticleState(id) => library
            .full_article(&id)
            .map(Box::new)
            .map(Event::ArticleState)
            .map_err(|error| error.to_string()),
        Command::SetLater { id, save } => {
            let generation = library
                .set_read_later(&id, save)
                .map_err(|e| e.to_string())?;
            if save && generation.is_none() {
                return Ok(Event::Done);
            }
            let url = if save {
                library.full_article(&id).map_err(|e| e.to_string())?.url
            } else {
                None
            };
            Ok(Event::LaterChanged {
                id,
                generation,
                url,
            })
        }
        Command::StoreOffline {
            background,
            id,
            generation,
            document,
        } => {
            let bytes = serde_json::to_vec(&document).map_err(|e| e.to_string())?;
            let saved = if background {
                library.store_download_if_missing(&id, generation, &bytes)
            } else {
                library.store_offline(&id, generation, &bytes)
            };
            if saved.map_err(|e| e.to_string())? {
                Ok(Event::OfflineReady { id, document })
            } else {
                Ok(Event::Done)
            }
        }
        Command::OpenArticle(id) => Ok(Event::Article {
            cached: library
                .offline_document(&id)
                .map_err(|e| e.to_string())?
                .and_then(|bytes| serde_json::from_slice(&bytes).ok()),
            article: Box::new(library.full_article(&id).map_err(|e| e.to_string())?),
            feed: library
                .reading_position(&id, false)
                .map_err(|e| e.to_string())?,
            full: library
                .reading_position(&id, true)
                .map_err(|e| e.to_string())?,
        }),
        Command::SavePosition {
            id,
            full_text,
            position,
        } => {
            library
                .save_reading_position(&id, full_text, position)
                .map_err(|e| e.to_string())?;
            Ok(Event::Done)
        }
        Command::Opened(id) => handle(library, Command::SetRead { id, read: true }),
        Command::ToggleRead(id) => {
            let read = library
                .toggle_article_read(&id, unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::ReadChanged { id, read })
        }
        Command::ToggleStar(id) => {
            let starred = library
                .toggle_article_starred(&id, unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::StarredChanged { id, starred })
        }
        Command::SetRead { id, read } => {
            library
                .mark_article_read(&id, read, unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::ReadChanged { id, read })
        }
        Command::SetStarred { id, starred } => {
            library
                .set_article_starred(&id, starred, unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::StarredChanged { id, starred })
        }
        Command::UnstarAll => {
            let changed = library
                .unstar_all(unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::Notice(format!(
                "Removed {} star{}",
                changed,
                if changed == 1 { "" } else { "s" }
            )))
        }
        Command::MarkAllRead(scope) => {
            library
                .mark_all_read(scope.borrowed()?, unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::MutationComplete)
        }
        Command::OpenFile(path) => {
            let document = read_document(&path)?;
            match feedlizard_core::parser::parse_with_source(&document, "file:///") {
                Ok(feed) => match feed.subscription_url {
                    Some(url) => handle(library, Command::ImportFeedDocument { url, document }),
                    None => Ok(Event::MissingFeedUrl { document }),
                },
                Err(_) => import_opml(library, &document),
            }
        }
        Command::ImportFeedDocument { url, document } => {
            let stats = library
                .ingest_document(&url, &document, unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::Notice(format!(
                "Feed imported with {} new article{}",
                stats.inserted,
                if stats.inserted == 1 { "" } else { "s" }
            )))
        }
        Command::ImportOpml(path) => {
            let input = read_document(&path)?;
            import_opml(library, &input)
        }
        Command::ExportOpml(path) => {
            library
                .export_backup(&path)
                .map_err(|error| error.to_string())?;
            Ok(Event::Notice("OPML export complete".into()))
        }
        Command::CreateFolder(name) => {
            library
                .create_folder(&name, None, unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::Notice("Folder created".into()))
        }
        Command::RenameFolder { id, name } => {
            library
                .rename_folder(id, &name, unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::Notice("Folder renamed".into()))
        }
        Command::DeleteFolder(id) => {
            library
                .delete_folder(id)
                .map_err(|error| error.to_string())?;
            Ok(Event::Notice(
                "Folder removed; its feeds were preserved".into(),
            ))
        }
        Command::RenameFeed { id, name } => {
            library
                .set_feed_custom_name(&id, name.as_deref(), unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::Notice("Feed name updated".into()))
        }
        Command::RemoveFeed(id) => {
            library
                .remove_subscription(&id)
                .map_err(|error| error.to_string())?;
            Ok(Event::FeedRemoved)
        }
        Command::MoveFeed { id, folder_id } => {
            library
                .move_feed(&id, folder_id, unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::Notice("Feed moved".into()))
        }
    }
}

fn import_opml(library: &mut Library, input: &str) -> Result<Event, String> {
    let stats = library
        .import_opml(input, unix_now())
        .map_err(|error| error.to_string())?;
    if stats.feeds_added == 0 && stats.duplicates == 0 && stats.failed_entries > 0 {
        return Err(
            "No subscriptions were imported. Check the feed addresses in the OPML file.".into(),
        );
    }
    let mut message = format!(
        "Imported {} feed{} and {} folder{}",
        stats.feeds_added,
        if stats.feeds_added == 1 { "" } else { "s" },
        stats.folders_created,
        if stats.folders_created == 1 { "" } else { "s" }
    );
    if stats.duplicates > 0 {
        message.push_str(&format!(" · {} already present", stats.duplicates));
    }
    if stats.failed_entries > 0 {
        message.push_str(&format!(" · {} invalid", stats.failed_entries));
    }
    Ok(Event::Notice(message))
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn today_tracks_local_midnight_through_both_clock_changes() {
        for (date, hours) in [
            ("2026-03-08T12:00[America/New_York]", 23),
            ("2026-11-01T12:00[America/New_York]", 25),
        ] {
            let day = date.parse().unwrap();
            let ArticleScope::Today { start, end } = day_window(&day).unwrap() else {
                panic!()
            };
            assert_eq!(end - start, hours * 3600);
            assert!(start <= day.timestamp().as_second() && end > day.timestamp().as_second());
        }
    }

    #[test]
    fn saved_full_text_survives_reopening_and_bad_cache_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved.db");
        let mut db = Library::open(&path).unwrap();
        db.ingest_document(
            "https://example.org/feed",
            include_str!("../../../fixtures/compatibility/json-feed.json"),
            1,
        )
        .unwrap();
        let id = db
            .article_page(ArticleScope::Library, 1, None)
            .unwrap()
            .items
            .remove(0)
            .stable_id;
        let generation = db.set_read_later(&id, true).unwrap().unwrap();
        let doc = feedlizard_reader::parse_feed_html(
            "<h2>A chapter</h2><p>Full <a href='https://example.org/'>story</a></p>",
            None,
        )
        .unwrap();
        handle(
            &mut db,
            Command::StoreOffline {
                background: false,
                id: id.clone(),
                generation,
                document: doc.clone(),
            },
        )
        .unwrap();
        // A background save can finish after the user has already read
        // and cached a newer manual extraction for this same bookmark.
        let late = feedlizard_reader::parse_feed_html("<p>Earlier copy</p>", None).unwrap();
        handle(
            &mut db,
            Command::StoreOffline {
                background: true,
                id: id.clone(),
                generation,
                document: late,
            },
        )
        .unwrap();
        drop(db);
        let mut db = Library::open(&path).unwrap();
        let Event::Article { cached, .. } =
            handle(&mut db, Command::OpenArticle(id.clone())).unwrap()
        else {
            panic!()
        };
        assert_eq!(cached, Some(doc));
        db.store_offline(&id, generation, b"bad cache").unwrap();
        assert!(matches!(
            handle(&mut db, Command::OpenArticle(id)).unwrap(),
            Event::Article { cached: None, .. }
        ));
    }

    #[test]
    fn invalid_imports_are_reported_instead_of_silently_skipped() {
        let mut library = Library::open(":memory:").unwrap();
        let bad = "<outline type='rss' text='Missing URL'/>";
        assert!(import_opml(&mut library, &format!("<opml><body>{bad}</body></opml>")).is_err());
        let mixed =
            format!("<opml><body>{bad}<outline xmlUrl='https://example.org/feed'/></body></opml>");
        let Event::Notice(msg) = import_opml(&mut library, &mixed).unwrap() else {
            panic!()
        };
        assert!(msg.contains("1 invalid"), "{msg}");
        assert_eq!(library.list_feeds().unwrap().len(), 1);
    }

    #[test]
    fn empty_export_is_rejected_before_opening_the_destination() {
        let mut library = Library::open(":memory:").unwrap();
        let dir = std::env::temp_dir().join(format!(
            "feedlizard-export-{}-{}",
            std::process::id(),
            unix_now()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("existing.opml");
        std::fs::write(&path, "previous backup").unwrap();
        let result = handle(&mut library, Command::ExportOpml(path.clone()));
        let contents = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(result.is_err());
        assert_eq!(contents, "previous backup");
    }

    #[test]
    fn shutdown_drains_queued_writes_before_returning() {
        let directory = tempfile::tempdir().unwrap();
        let db = directory.path().join("reader.db");
        let id = {
            let mut library = Library::open(&db).unwrap();
            library
                .ingest_document(
                    "https://example.org/feed",
                    include_str!("../../../fixtures/compatibility/json-feed.json"),
                    1,
                )
                .unwrap();
            library
                .article_page(ArticleScope::Library, 1, None)
                .unwrap()
                .items
                .remove(0)
                .stable_id
        };
        let (worker, mut events) = Worker::start(db.clone());
        worker.send(Command::CreateFolder("Linux".into()));
        worker.send(Command::LoadNavigation);
        assert!(matches!(events.blocking_recv(), Some(Event::Notice(_))));
        let Some(Event::Navigation { folders, .. }) = events.blocking_recv() else {
            panic!("expected the updated library");
        };
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].name, "Linux");
        worker.send(Command::SetRead {
            id: id.clone(),
            read: true,
        });
        worker.send(Command::LoadNavigation);
        worker.send(Command::SetStarred {
            id: id.clone(),
            starred: true,
        });
        for progress in [0.1, 0.4, 0.8] {
            worker.send(Command::SavePosition {
                id: id.clone(),
                full_text: false,
                position: ReadingPosition {
                    progress,
                    ..Default::default()
                },
            });
        }
        drop(worker);
        let library = Library::open(&db).unwrap();
        let article = library.full_article(&id).unwrap();
        assert!(article.is_read && article.is_starred);
        assert_eq!(
            library
                .reading_position(&id, false)
                .unwrap()
                .unwrap()
                .progress,
            0.8
        );
        assert!(events.is_closed());
    }

    #[test]
    fn shutdown_handles_database_open_failure() {
        // SQLite cannot open a directory as a database.
        let (worker, mut events) = Worker::start(std::env::temp_dir());
        drop(worker);
        assert!(matches!(events.try_recv(), Ok(Event::Error(_))));
        assert!(matches!(
            events.try_recv(),
            Err(mailbox::error::TryRecvError::Disconnected)
        ));
    }
}
