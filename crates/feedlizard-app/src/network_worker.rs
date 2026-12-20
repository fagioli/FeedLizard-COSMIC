use feedlizard_network::{CancellationToken, FetchPolicy, HttpClient};
use feedlizard_reader::Document;
use feedlizard_refresh::{AddFeedResult, RefreshConfig, RefreshCoordinator, RefreshSummary};
use feedlizard_storage::Library;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};
use tokio::sync::mpsc as mailbox;

#[derive(Debug)]
pub enum Command {
    AddFeed(String),
    AddDiscoveredFeeds(Vec<(String, String)>),
    RefreshFeed(String),
    RefreshAll,
    DiscoverArticleImages(Vec<(String, String)>),
    DiscoverFavicons(Vec<(String, String)>),
    ExtractArticle {
        article_id: String,
        url: String,
    },
    Download {
        id: String,
        generation: i64,
        url: String,
    },
}

#[derive(Debug)]
pub struct RefreshCounts {
    pub headlines: Vec<(String, String)>,
    pub summary: RefreshSummary,
    pub inserted: HashMap<String, usize>,
}

#[derive(Debug)]
pub enum Event {
    AlreadySubscribed(String),
    FeedAdded {
        feed_id: String,
        articles: usize,
    },
    DiscoveryCandidates(Vec<(String, Option<String>)>),
    DiscoveredFeedsAdded {
        added: usize,
        existing: usize,
        articles: usize,
        failures: Vec<String>,
    },
    FeedRefreshed {
        inserted: usize,
        failed: bool,
    },
    RefreshComplete(Result<RefreshCounts, String>),
    ArticleImagesDiscovered(Vec<(String, String)>),
    FaviconsDiscovered(Vec<(String, String)>),
    Downloaded {
        id: String,
        generation: i64,
        document: Option<Document>,
    },
    ArticleExtracted {
        article_id: String,
        document: Document,
    },
    ArticleExtractionFailed {
        article_id: String,
        error: String,
    },
    Error(String),
}

impl Command {
    // Always finish the request that failed. In particular, a failure in the
    // image or extraction worker must not end a concurrent feed refresh.
    fn failed(self, error: String) -> Event {
        match self {
            Self::Download { id, generation, .. } => Event::Downloaded {
                id,
                generation,
                document: None,
            },
            Self::RefreshAll => Event::RefreshComplete(Err(error)),
            Self::ExtractArticle { article_id, .. } => {
                Event::ArticleExtractionFailed { article_id, error }
            }
            _ => Event::Error(error),
        }
    }
}

#[derive(Clone)]
pub struct NetworkWorker {
    feeds: Sender<Command>,
    enrichment: Sender<Command>,
    reader: Sender<Command>,
    offline: Sender<Command>,
}

impl NetworkWorker {
    pub fn start(database_path: PathBuf) -> (Self, mailbox::UnboundedReceiver<Event>) {
        let (event_sender, event_receiver) = mailbox::unbounded_channel();
        let start_worker = |name: &str| {
            let (sender, commands) = mpsc::channel();
            let events = event_sender.clone();
            let path = database_path.clone();
            thread::Builder::new()
                .name(format!("feedlizard-{name}"))
                .spawn(move || run(path, commands, events))
                .expect("network worker starts");
            sender
        };
        (
            Self {
                feeds: start_worker("network"),
                enrichment: start_worker("enrichment"),
                reader: start_worker("extract"),
                offline: start_worker("offline"),
            },
            event_receiver,
        )
    }

    pub fn send(&self, command: Command) {
        // Keep subscription writes ordered. A slow site in an icon discovery
        // batch should never delay opening a story or refreshing the library.
        let sender = match command {
            Command::DiscoverArticleImages(_) | Command::DiscoverFavicons(_) => &self.enrichment,
            Command::Download { .. } => &self.offline,
            Command::ExtractArticle { .. } => &self.reader,
            _ => &self.feeds,
        };
        let _ = sender.send(command);
    }
}

// Keep the subscription prompt and the feed health report consistent.
// Raw transport and parser details can contain private feed addresses.
pub(crate) fn feed_problem(status: Option<u16>) -> String {
    match status {
        Some(401 | 403) => "Access denied. Check the subscription address or permission.".into(),
        Some(n @ (404 | 410)) => format!("Feed not found (HTTP {n}). Check the address."),
        Some(429) => "Publisher rate limit. Wait before retrying.".into(),
        Some(n) if n >= 500 => format!("Publisher server error (HTTP {n})."),
        Some(200..=299) => "The response could not be read as a feed.".into(),
        Some(n) => format!("HTTP {n}. Check the feed address."),
        None => "Couldn’t load the feed. Check the connection and address.".into(),
    }
}

fn subscription_error(error: feedlizard_refresh::RefreshError) -> String {
    use feedlizard_network::NetworkErrorKind;
    use feedlizard_refresh::RefreshError;
    match error {
        RefreshError::InvalidUrl => "Enter an HTTP or HTTPS feed address.".into(),
        RefreshError::Parse(_) => {
            "Couldn’t read this feed. Check the address or try another feed.".into()
        }
        RefreshError::Storage(_) => {
            "Couldn’t save this subscription. Check your library and disk space.".into()
        }
        RefreshError::Network(error) => match error.kind {
            NetworkErrorKind::Timeout => {
                "The site took too long to respond. Try again later.".into()
            }
            NetworkErrorKind::Tls => "Couldn’t establish a secure connection to this site.".into(),
            NetworkErrorKind::OversizedResponse => "This feed is too large to load.".into(),
            NetworkErrorKind::Cancelled => "Subscription canceled.".into(),
            _ => feed_problem(error.status),
        },
    }
}

fn report_unavailable(
    commands: Receiver<Command>,
    events: mailbox::UnboundedSender<Event>,
    error: String,
) {
    for command in commands {
        if events.send(command.failed(error.clone())).is_err() {
            break;
        }
    }
}

fn run(
    database_path: PathBuf,
    commands: Receiver<Command>,
    events: mailbox::UnboundedSender<Event>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            return report_unavailable(
                commands,
                events,
                format!("Network runtime failed: {error}"),
            );
        }
    };
    let client = match HttpClient::new(FetchPolicy::default()) {
        Ok(client) => client,
        Err(error) => return report_unavailable(commands, events, error.to_string()),
    };
    let coordinator = RefreshCoordinator::new(client.clone(), RefreshConfig::default());
    // The article extractor needs no database. Open the other workers'
    // connections only after their first request.
    let mut connection = None;
    while let Ok(command) = commands.recv() {
        let token = CancellationToken::default();
        if let Command::ExtractArticle { article_id, url } = command {
            let event = extract(&runtime, &client, article_id, &url, &token);
            let _ = events.send(event);
            continue;
        }
        if let Command::Download {
            id,
            generation,
            url,
        } = command
        {
            let document = match extract(&runtime, &client, id.clone(), &url, &token) {
                Event::ArticleExtracted { document, .. }
                    if document
                        .blocks
                        .iter()
                        .any(|block| block.as_text().is_some()) =>
                {
                    Some(document)
                }
                _ => None,
            };
            let _ = events.send(Event::Downloaded {
                id,
                generation,
                document,
            });
            continue;
        }
        let library = match &mut connection {
            Some(library) => library,
            None => match Library::open(&database_path) {
                Ok(library) => connection.insert(library),
                Err(error) => {
                    let _ = events.send(command.failed(error.to_string()));
                    continue;
                }
            },
        };
        let event = match command {
            Command::AddFeed(url) => {
                match runtime.block_on(coordinator.add_url(library, &url, &token)) {
                    Ok(AddFeedResult::AlreadySubscribed { feed_id }) => {
                        Event::AlreadySubscribed(feed_id)
                    }
                    Ok(AddFeedResult::Added { feed_id, ingest }) => Event::FeedAdded {
                        feed_id,
                        articles: ingest.inserted,
                    },
                    Ok(AddFeedResult::Candidates(result)) => Event::DiscoveryCandidates(
                        result
                            .candidates
                            .into_iter()
                            .map(|candidate| (candidate.url, candidate.title_hint))
                            .collect(),
                    ),
                    Err(error) => Event::Error(subscription_error(error)),
                }
            }
            Command::AddDiscoveredFeeds(entries) => {
                let mut added = 0;
                let mut existing = 0;
                let mut articles = 0;
                let mut failures = Vec::new();
                for (name, url) in entries {
                    match runtime.block_on(coordinator.add_url(library, &url, &token)) {
                        Ok(AddFeedResult::Added { ingest, .. }) => {
                            added += 1;
                            articles += ingest.inserted;
                        }
                        Ok(AddFeedResult::AlreadySubscribed { .. }) => existing += 1,
                        Ok(AddFeedResult::Candidates(_)) => failures.push(name),
                        Err(_) => failures.push(name),
                    }
                }
                Event::DiscoveredFeedsAdded {
                    added,
                    existing,
                    articles,
                    failures,
                }
            }
            Command::RefreshFeed(feed_id) => {
                match runtime.block_on(coordinator.refresh_one(library, &feed_id, &token)) {
                    Ok(result) => Event::FeedRefreshed {
                        inserted: result.inserted,
                        failed: matches!(result.state, feedlizard_refresh::RefreshState::Failed),
                    },
                    Err(error) => Event::Error(error.to_string()),
                }
            }
            Command::RefreshAll => {
                let before = library.last_row();
                Event::RefreshComplete(
                    runtime
                        .block_on(coordinator.refresh_all(library, &token))
                        .map(|result| RefreshCounts {
                            headlines: library.new_headlines(before),
                            summary: result.summary,
                            inserted: result
                                .feeds
                                .into_iter()
                                .filter(|feed| feed.inserted > 0)
                                .map(|feed| (feed.feed_id, feed.inserted))
                                .collect(),
                        })
                        .map_err(|error| error.to_string()),
                )
            }
            Command::DiscoverArticleImages(candidates) => {
                let images =
                    runtime.block_on(coordinator.discover_article_images(candidates, &token));
                for (article_id, image_url) in &images {
                    if let Err(error) = library.set_article_image(article_id, image_url) {
                        eprintln!("Could not persist discovered article image: {error}");
                    }
                }
                Event::ArticleImagesDiscovered(images)
            }
            Command::DiscoverFavicons(candidates) => {
                let client = client.clone();
                let icons = runtime.block_on(async move {
                    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(6));
                    let mut tasks = tokio::task::JoinSet::new();
                    for (feed_id, site_url) in candidates.into_iter().take(100) {
                        let client = client.clone();
                        let semaphore = semaphore.clone();
                        tasks.spawn(async move {
                            let _permit = semaphore.acquire_owned().await.ok()?;
                            let token = CancellationToken::default();
                            client
                                .discover_site_icon(&site_url, &token)
                                .await
                                .ok()
                                .flatten()
                                .map(|url| (feed_id, url))
                        });
                    }
                    let mut icons = Vec::new();
                    while let Some(result) = tasks.join_next().await {
                        if let Ok(Some(icon)) = result {
                            icons.push(icon);
                        }
                    }
                    icons
                });
                for (feed_id, icon_url) in &icons {
                    if let Err(error) = library.set_feed_favicon(feed_id, icon_url) {
                        eprintln!("Could not persist discovered favicon: {error}");
                    }
                }
                Event::FaviconsDiscovered(icons)
            }
            Command::Download { .. } | Command::ExtractArticle { .. } => {
                unreachable!("handled before opening the library")
            }
        };
        let _ = events.send(event);
    }
}

fn extract(
    runtime: &tokio::runtime::Runtime,
    client: &HttpClient,
    article_id: String,
    url: &str,
    token: &CancellationToken,
) -> Event {
    let result = runtime
        .block_on(client.fetch_article_html(url, token))
        .map_err(|error| format!("Could not load full article: {error}"))
        .and_then(|response| {
            feedlizard_reader::extract_article(&response.body, &response.final_url)
                .map_err(|error| format!("Could not extract full article: {error}"))
        });
    match result {
        Ok(document) if !document.blocks.is_empty() => Event::ArticleExtracted {
            article_id,
            document,
        },
        Ok(_) => Event::ArticleExtractionFailed {
            article_id,
            error: "The full article did not contain readable content".into(),
        },
        Err(error) => Event::ArticleExtractionFailed { article_id, error },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscription_errors_keep_status_and_omit_private_details() {
        use feedlizard_network::{NetworkError, NetworkErrorKind};
        use feedlizard_refresh::RefreshError;
        let private = "https://example.org/feed?token=private";
        let mut missing = NetworkError::new_for_refresh(NetworkErrorKind::NotFound, private);
        missing.status = Some(404);
        let message = subscription_error(missing.into());
        assert!(message.contains("404") && message.contains("address"));
        assert!(!message.contains("private"));
        assert!(!subscription_error(RefreshError::Parse(private.into())).contains("private"));
        assert!(feed_problem(Some(429)).contains("Wait"));
    }

    #[test]
    fn unavailable_worker_completes_every_request() {
        let (tx, commands) = mpsc::channel();
        let (events, mut rx) = mailbox::unbounded_channel();
        tx.send(Command::DiscoverFavicons(vec![])).unwrap();
        tx.send(Command::RefreshAll).unwrap();
        tx.send(Command::ExtractArticle {
            article_id: "story".into(),
            url: "https://example.org/story".into(),
        })
        .unwrap();
        drop(tx);
        report_unavailable(commands, events, "Offline".into());
        assert!(matches!(rx.try_recv(), Ok(Event::Error(_))));
        assert!(matches!(rx.try_recv(), Ok(Event::RefreshComplete(Err(_)))));
        assert!(matches!(
            rx.try_recv(),
            Ok(Event::ArticleExtractionFailed { article_id, .. }) if article_id == "story"
        ));
    }
}
