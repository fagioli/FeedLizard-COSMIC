use feedlizard_storage::{
    ArticleListItem, ArticleScope, FeedRecord, FolderRecord, FullArticle, Library, LibraryStats,
    PageCursor,
};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};
use tokio::sync::mpsc as mailbox;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnedScope {
    Library,
    Unread,
    Starred,
    Feed(String),
    Folder(i64),
}

impl OwnedScope {
    fn borrowed(&self) -> ArticleScope<'_> {
        match self {
            Self::Library => ArticleScope::Library,
            Self::Unread => ArticleScope::Unread,
            Self::Starred => ArticleScope::Starred,
            Self::Feed(id) => ArticleScope::Feed(id),
            Self::Folder(id) => ArticleScope::Folder(*id),
        }
    }
}

#[derive(Debug)]
pub enum Command {
    LoadNavigation,
    LoadArticles(OwnedScope),
    LoadMore(OwnedScope, PageCursor),
    Search(String),
    OpenArticle(String),
    RefreshArticleState(String),
    SetRead { id: String, read: bool },
    SetStarred { id: String, starred: bool },
    UnstarAll,
    MarkAllRead(OwnedScope),
    OpenFile(PathBuf),
    ImportFeedDocument { url: String, document: String },
    ImportOpml(PathBuf),
    ExportOpml(PathBuf),
    CreateFolder(String),
    RenameFolder { id: i64, name: String },
    DeleteFolder(i64),
    RenameFeed { id: String, name: Option<String> },
    RemoveFeed(String),
    MoveFeed { id: String, folder_id: Option<i64> },
}

#[derive(Debug)]
pub enum Event {
    Navigation {
        feeds: Vec<FeedRecord>,
        folders: Vec<FolderRecord>,
        unread_by_feed: Vec<(String, i64)>,
        stats: LibraryStats,
    },
    Articles {
        scope: OwnedScope,
        items: Vec<ArticleListItem>,
        next: Option<PageCursor>,
        append: bool,
    },
    SearchResults {
        query: String,
        items: Vec<ArticleListItem>,
    },
    Article(Box<FullArticle>),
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
    finished: Receiver<()>,
}

impl Worker {
    pub fn start(database_path: PathBuf) -> (Self, mailbox::UnboundedReceiver<Event>) {
        let (command_sender, command_receiver) = mpsc::channel();
        let (event_sender, event_receiver) = mailbox::unbounded_channel();
        let (done, finished) = mpsc::channel();
        let startup_errors = event_sender.clone();
        if let Err(error) = thread::Builder::new()
            .name("feedlizard-storage".into())
            .spawn(move || {
                run(database_path, command_receiver, event_sender);
                let _ = done.send(());
            })
        {
            let _ = startup_errors.send(Event::Error(format!(
                "Could not start the storage worker. {error}"
            )));
        }
        (
            Self {
                sender: Some(command_sender),
                finished,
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
        drop(self.sender.take());
        // Allow SQLite's five-second busy timeout plus a little time to
        // commit and close. A blocked file import must not hang shutdown.
        if let Err(mpsc::RecvTimeoutError::Timeout) =
            self.finished.recv_timeout(Duration::from_secs(6))
        {
            eprintln!("Timed out waiting for FeedLizard to finish saving the library.");
        }
    }
}

fn read_document(path: &std::path::Path) -> Result<String, String> {
    use std::io::Read;
    let limit = feedlizard_core::parser::MAX_DOCUMENT_BYTES;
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
) {
    let mut library = match Library::open(database_path) {
        Ok(library) => library,
        Err(error) => {
            let _ = events.send(Event::Error(error.to_string()));
            return;
        }
    };
    while let Ok(command) = commands.recv() {
        let result = handle(&mut library, command);
        match result {
            Ok(event) => {
                let _ = events.send(event);
            }
            Err(error) => {
                let _ = events.send(Event::Error(error));
            }
        }
    }
}

fn handle(library: &mut Library, command: Command) -> Result<Event, String> {
    match command {
        Command::LoadNavigation => Ok(Event::Navigation {
            feeds: library.list_feeds().map_err(|error| error.to_string())?,
            folders: library.list_folders().map_err(|error| error.to_string())?,
            unread_by_feed: library
                .unread_counts_by_feed()
                .map_err(|error| error.to_string())?,
            stats: library.stats().map_err(|error| error.to_string())?,
        }),
        Command::LoadArticles(scope) => {
            let page = library
                .article_page(scope.borrowed(), 100, None)
                .map_err(|error| error.to_string())?;
            Ok(Event::Articles {
                scope,
                items: page.items,
                next: page.next,
                append: false,
            })
        }
        Command::LoadMore(scope, cursor) => {
            let page = library
                .article_page(scope.borrowed(), 100, Some(&cursor))
                .map_err(|error| error.to_string())?;
            Ok(Event::Articles {
                scope,
                items: page.items,
                next: page.next,
                append: true,
            })
        }
        Command::Search(query) => {
            let items = library
                .search(&query, 100)
                .map_err(|error| error.to_string())?;
            Ok(Event::SearchResults { query, items })
        }
        Command::RefreshArticleState(id) => library
            .full_article(&id)
            .map(Box::new)
            .map(Event::ArticleState)
            .map_err(|error| error.to_string()),
        Command::OpenArticle(id) => library
            .full_article(&id)
            .map(Box::new)
            .map(Event::Article)
            .map_err(|error| error.to_string()),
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
                .mark_all_read(scope.borrowed(), unix_now())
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
            let output = library
                .export_opml_now()
                .map_err(|error| error.to_string())?;
            std::fs::write(path, output).map_err(|error| error.to_string())?;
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
    Ok(Event::Notice(format!(
        "Imported {} feed{} and {} folder{}",
        stats.feeds_added,
        if stats.feeds_added == 1 { "" } else { "s" },
        stats.folders_created,
        if stats.folders_created == 1 { "" } else { "s" }
    )))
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
    fn shutdown_drains_queued_writes_before_returning() {
        let (worker, mut events) = Worker::start(":memory:".into());
        worker.send(Command::CreateFolder("Linux".into()));
        worker.send(Command::LoadNavigation);
        drop(worker);

        // No polling or sleeps. The write and subsequent read must both
        // have completed and the worker must have closed its event stream.
        assert!(matches!(events.try_recv(), Ok(Event::Notice(_))));
        let Event::Navigation { folders, .. } = events.try_recv().unwrap() else {
            panic!("expected the updated library");
        };
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].name, "Linux");
        assert!(matches!(
            events.try_recv(),
            Err(mailbox::error::TryRecvError::Disconnected)
        ));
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
