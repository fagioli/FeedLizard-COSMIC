//! The library owns presentation state. Database queries and HTTP work live
//! in the workers. Ignore obsolete results if the reader has moved on.
use super::*;
use crate::media::site_icon;
use cosmic::widget::icon;
use feedlizard_storage::{ArticleListItem, FeedRecord, FolderRecord, LibraryStats, PageCursor};
use std::collections::HashMap;

pub struct Library {
    pub ready: bool,
    pub scope: Scope,
    pub nav: nav_bar::Model,
    pub icon_rows: HashMap<String, Vec<nav_bar::Id>>,
    pub folders: Vec<FolderRecord>,
    pub feeds: Vec<FeedRecord>,
    pub stats: LibraryStats,
    pub items: Vec<ArticleListItem>,
    pub selected: Option<String>,
    pub query: String,
    pub search_serial: u64,
    pub more: Option<PageCursor>,
    pub pending: usize,
    pub loading: bool,
    opening: Option<String>,
    submit_pending: bool,
}
impl Default for Library {
    fn default() -> Self {
        Self {
            ready: false,
            scope: Scope::Unread,
            nav: nav_bar::Model::default(),
            icon_rows: HashMap::new(),
            folders: vec![],
            feeds: vec![],
            stats: LibraryStats::default(),
            items: vec![],
            selected: None,
            query: String::new(),
            search_serial: 0,
            more: None,
            opening: None,
            submit_pending: false,
            pending: 0,
            loading: true,
        }
    }
}

fn counted(name: &str, n: i64) -> String {
    if n > 0 {
        format!("{name}  ·  {n}")
    } else {
        name.to_owned()
    }
}
impl Library {
    fn rebuild(&mut self, counts: Vec<(String, i64)>, media: &Media) {
        let counts = counts.into_iter().collect::<HashMap<_, _>>();
        let mut nav = nav_bar::Model::default();
        for (name, symbol, scope, count) in [
            (
                "Unread",
                "mail-unread-symbolic",
                Scope::Unread,
                self.stats.unread,
            ),
            (
                "Library",
                "view-list-symbolic",
                Scope::Library,
                self.stats.articles,
            ),
            (
                "Starred",
                "starred-symbolic",
                Scope::Starred,
                self.stats.starred,
            ),
        ] {
            nav.insert()
                .text(counted(name, count))
                .icon(crate::symbols::symbol(symbol).icon())
                .data(scope);
        }
        self.icon_rows.clear();
        let mut groups: HashMap<_, Vec<_>> = HashMap::new();
        for feed in &self.feeds {
            groups.entry(feed.folder_id).or_default().push(feed);
        }
        let mut first = true;
        for folder in self.folders.iter().map(Some).chain(std::iter::once(None)) {
            let feeds = groups.remove(&folder.map(|f| f.id)).unwrap_or_default();
            if let Some(folder) = folder {
                let count = feeds.iter().filter_map(|f| counts.get(&f.stable_id)).sum();
                nav.insert()
                    .text(counted(&folder.name, count))
                    .icon(icon::from_name("folder-symbolic"))
                    .divider_above(first)
                    .data(Scope::Folder(folder.id));
                first = false;
            }
            for feed in feeds {
                let count = counts.get(&feed.stable_id).copied().unwrap_or_default();
                let url = site_icon(feed);
                let symbol = url
                    .as_ref()
                    .and_then(|u| media.sites.get(u))
                    .cloned()
                    .unwrap_or_else(|| {
                        icon::from_name("application-rss+xml-symbolic")
                            .size(18)
                            .into()
                    });
                let title = if feed.consecutive_failures > 0 {
                    format!("{}  ⚠", feed.display_name)
                } else {
                    feed.display_name.clone()
                };
                let id = nav
                    .insert()
                    .text(counted(&title, count))
                    .icon(symbol)
                    .divider_above(first)
                    .indent(if folder.is_some() { 1 } else { 0 })
                    .data(Scope::Feed(feed.stable_id.clone()))
                    .id();
                first = false;
                if let Some(url) = url {
                    self.icon_rows.entry(url).or_default().push(id);
                }
            }
        }
        self.nav = nav;
        self.activate();
    }

    fn activate(&mut self) {
        let selected = self
            .nav
            .iter()
            .find(|&id| self.nav.data::<Scope>(id) == Some(&self.scope));
        if let Some(id) = selected {
            self.nav.activate(id);
        }
    }
    pub fn selected_index(&self) -> Option<usize> {
        self.selected
            .as_ref()
            .and_then(|id| self.items.iter().position(|row| row.stable_id == *id))
    }
    fn update_row(&mut self, id: &str, read: Option<bool>, star: Option<bool>) {
        if let Some(item) = self.items.iter_mut().find(|row| row.stable_id == id) {
            if let Some(value) = read {
                item.is_unread = !value;
            }
            if let Some(value) = star {
                item.is_starred = value;
            }
        }
    }
    fn begin_reload(&mut self) {
        self.loading = true;
        self.pending = 0;
        self.more = None;
    }

    // Use the scope visible at completion, even if it changed mid-refresh.
    // Return true to fill an empty list, otherwise leave existing rows in place.
    fn record_automatic_refresh(&mut self, inserted: &HashMap<String, usize>) -> bool {
        if !self.query.trim().is_empty() || inserted.is_empty() {
            return false;
        }
        let count = match &self.scope {
            Scope::Library | Scope::Unread => inserted.values().sum(),
            Scope::Feed(id) => inserted.get(id).copied().unwrap_or_default(),
            Scope::Folder(id) => self
                .feeds
                .iter()
                .filter(|feed| feed.folder_id == Some(*id))
                .filter_map(|feed| inserted.get(&feed.stable_id))
                .sum(),
            Scope::Starred => 0,
        };
        if self.items.is_empty() {
            return count > 0;
        }
        self.pending += count;
        false
    }

    fn replace(&mut self, items: Vec<ArticleListItem>, more: Option<PageCursor>, append: bool) {
        if append {
            self.items.extend(items);
        } else {
            self.items = items;
            if self.selected_index().is_none() {
                self.selected = None;
            }
        }
        self.more = more;
        self.loading = false;
    }
}

impl FeedLizard {
    pub fn reload(&mut self) {
        self.library.begin_reload();
        let query = self.library.query.trim();
        self.worker.send(if query.is_empty() {
            Command::LoadArticles(self.library.scope.clone())
        } else {
            Command::Search(query.to_owned())
        });
    }
    pub fn reload_all(&mut self) {
        self.worker.send(Command::LoadNavigation);
        self.reload();
        if let Some(article) = &self.reading.article {
            self.worker
                .send(Command::RefreshArticleState(article.stable_id.clone()));
        }
    }
    pub fn load_more(&mut self) {
        if let Some(cursor) = self.library.more.take() {
            self.worker
                .send(Command::LoadMore(self.library.scope.clone(), cursor));
        }
    }
    pub fn select(&mut self, scope: Scope) -> Job {
        let leave_book = if self.reading.book {
            self.read(Read::Back)
        } else {
            Task::none()
        };
        self.search_focused = false;
        self.show_reader = false;
        self.library.scope = scope;
        self.library.activate();
        self.library.query.clear();
        self.library.search_serial += 1;
        self.library.selected = None;
        self.library.opening = None;
        self.library.submit_pending = false;
        self.library.items.clear();
        self.reading.clear();
        self.media.load_article(&self.reading);
        self.reload();
        Task::batch([leave_book, top("stories")])
    }
    pub fn search(&mut self, text: String) -> Job {
        self.library.query = text;
        self.library.submit_pending = false;
        self.library.search_serial += 1;
        let serial = self.library.search_serial;
        self.library.selected = None;
        self.library.opening = None;
        self.show_reader = false;
        if self.library.query.trim().is_empty() {
            self.reload();
            return top("stories");
        }
        self.library.begin_reload();
        Task::batch([
            top("stories"),
            Task::perform(
                async { tokio::time::sleep(Duration::from_millis(160)).await },
                move |_| Action::App(Message::TickSearch(serial)),
            ),
        ])
    }
    pub fn submit_search(&mut self) -> Job {
        // Enter may arrive before the debounced search has even started.
        if self.library.loading && !self.library.query.trim().is_empty() {
            self.library.submit_pending = true;
            self.library.search_serial += 1;
            self.reload();
            return Task::none();
        }
        self.open_selected()
    }
    pub fn open_selected(&mut self) -> Job {
        if self.library.loading {
            return Task::none();
        }
        let index = self.library.selected_index().unwrap_or(0);
        let Some(row) = self.library.items.get(index) else {
            return Task::none();
        };
        self.open(row.stable_id.clone());
        widget::text_input::focus(widget::Id::new("unfocus-reader"))
    }
    pub fn open(&mut self, id: String) {
        self.library.selected = Some(id.clone());
        self.library.submit_pending = false;
        self.library.opening = Some(id.clone());
        self.worker.send(Command::OpenArticle(id));
    }
    pub fn refresh(&mut self, automatic: bool) -> Job {
        if self.refreshing || self.library.feeds.is_empty() {
            return Task::none();
        }
        self.refreshing = true;
        self.automatic = automatic;
        self.network.send(Network::RefreshAll);
        Task::none()
    }
    pub fn storage_event(&mut self, event: worker::Event) -> Job {
        use worker::Event;
        match event {
            Event::Navigation {
                feeds,
                folders,
                unread_by_feed,
                stats,
            } => {
                let orphan = match &self.library.scope {
                    Scope::Feed(id) => !feeds.iter().any(|f| f.stable_id == *id),
                    Scope::Folder(id) => !folders.iter().any(|f| f.id == *id),
                    _ => false,
                };
                if self.library.feeds != feeds {
                    self.media.load_icons(&feeds, &self.network);
                }
                self.library.ready = true;
                self.library.feeds = feeds;
                self.library.folders = folders;
                self.library.stats = stats;
                self.library.rebuild(unread_by_feed, &self.media);
                if let Some(integration) = &self.integration {
                    integration.notify_unread_changed();
                }
                if orphan {
                    return self.select(Scope::Library);
                }
            }
            Event::Articles {
                scope,
                items,
                next,
                append,
            } => {
                if self.library.scope == scope
                    && self.library.query.trim().is_empty()
                    && (!append || !self.library.loading)
                {
                    self.media.load_list(&items, append, &self.network);
                    self.library.replace(items, next, append);
                }
            }
            Event::SearchResults { query, items } => {
                if self.library.query.trim() == query {
                    self.media.load_list(&items, false, &self.network);
                    self.library.replace(items, None, false);
                    if std::mem::take(&mut self.library.submit_pending) && !self.dialogs.is_open() {
                        return self.open_selected();
                    }
                }
            }
            Event::Article(mut article) => {
                if self.library.opening.as_ref() != Some(&article.stable_id) {
                    return Task::none();
                }
                self.library.opening = None;
                if !article.is_read {
                    self.worker.send(Command::SetRead {
                        id: article.stable_id.clone(),
                        read: true,
                    });
                    article.is_read = true;
                }
                let progress = self.reading.open(*article);
                if progress.is_none() {
                    self.media.load_article(&self.reading);
                }
                self.show_reader = true;
                self.search_focused = false;
                return scrollable::snap_to(
                    "article".into(),
                    scrollable::RelativeOffset {
                        x: None,
                        y: Some(progress.unwrap_or_default()),
                    },
                );
            }
            Event::ArticleState(article) => {
                if let Some(open) = self
                    .reading
                    .article
                    .as_mut()
                    .filter(|a| a.stable_id == article.stable_id)
                {
                    open.is_read = article.is_read;
                    open.is_starred = article.is_starred;
                    open.feed_name = article.feed_name;
                }
            }
            Event::ReadChanged { id, read } => {
                self.library.update_row(&id, Some(read), None);
                if let Some(open) = self.reading.article.as_mut().filter(|a| a.stable_id == id) {
                    open.is_read = read;
                }
                self.worker.send(Command::LoadNavigation);
            }
            Event::StarredChanged { id, starred } => {
                self.library.update_row(&id, None, Some(starred));
                if let Some(open) = self.reading.article.as_mut().filter(|a| a.stable_id == id) {
                    open.is_starred = starred;
                }
                if self.library.scope == Scope::Starred && self.library.query.trim().is_empty() {
                    self.reload();
                }
                self.worker.send(Command::LoadNavigation);
            }
            Event::MissingFeedUrl { document } => self.dialogs.missing_url(document),
            Event::FeedRemoved => {
                self.worker.send(Command::LoadNavigation);
                let reset = self.select(Scope::Unread);
                return Task::batch([reset, self.toast("Unsubscribed")]);
            }
            Event::MutationComplete => self.reload_all(),
            Event::Notice(message) => {
                self.reload_all();
                return self.toast(message);
            }
            Event::Error(error) => {
                self.library.loading = false;
                self.library.submit_pending = false;
                if !self.library.ready {
                    self.startup_error = Some(error);
                } else {
                    return self.toast(error);
                }
            }
        }
        Task::none()
    }
    pub fn network_event(&mut self, event: network_worker::Event) -> Job {
        use network_worker::Event;
        let automatic = finish_refresh(&event, &mut self.refreshing, &mut self.automatic);
        match event {
            Event::FeedAdded { feed_id, articles } => {
                self.worker.send(Command::LoadNavigation);
                return Task::batch([
                    self.select(Scope::Feed(feed_id)),
                    self.toast(format!("Subscribed  ·  {}", added(articles))),
                ]);
            }
            Event::DiscoveryCandidates(candidates) => {
                if candidates.is_empty() {
                    return self.toast("No feeds found on this site");
                }
                self.dialogs.candidates(candidates);
            }
            Event::DiscoveredFeedsAdded {
                added: count,
                articles,
                failures,
            } => {
                self.reload_all();
                let mut message = format!("Subscribed to {count}  ·  {}", added(articles));
                if !failures.is_empty() {
                    message.push_str(&format!("  ·  Failed to add {}", failures.join(", ")))
                }
                return self.toast(message);
            }
            Event::FeedRefreshed { inserted, failed } => {
                self.reload_all();
                return self.toast(if failed {
                    "Couldn’t refresh this feed".into()
                } else {
                    added(inserted)
                });
            }
            Event::RefreshComplete(result) => {
                let counts = match result {
                    Ok(data) => data,
                    Err(err) => return self.toast(err),
                };
                self.worker.send(Command::LoadNavigation);
                if automatic {
                    if self.library.record_automatic_refresh(&counts.inserted) {
                        self.reload();
                    }
                } else {
                    self.reload();
                    let mut msg = added(counts.inserted.values().sum());
                    if counts.summary.failed > 0 {
                        msg.push_str(&format!(
                            "  ·  {} feeds couldn’t refresh",
                            counts.summary.failed
                        ));
                    }
                    return self.toast(msg);
                }
            }
            Event::ArticleImagesDiscovered(images) => {
                for (id, url) in images {
                    if let Some(item) = self
                        .library
                        .items
                        .iter_mut()
                        .find(|row| row.stable_id == id)
                    {
                        self.media.thumbnail(&url);
                        item.thumbnail_url = Some(url);
                    }
                }
            }
            Event::FaviconsDiscovered(icons) => {
                if !icons.is_empty() {
                    self.worker.send(Command::LoadNavigation);
                }
            }
            Event::ArticleExtracted {
                article_id,
                document,
            } => {
                if self.reading.extracted(&article_id, Ok(document)) {
                    self.media.load_article(&self.reading);
                    return top("article");
                }
            }
            Event::ArticleExtractionFailed { article_id, error } => {
                self.reading.extracted(&article_id, Err(error));
            }
            Event::Error(error) => return self.toast(error),
        }
        Task::none()
    }
}

// An earlier add or single-feed request can fail while RefreshAll is queued.
// Only consume the automatic flag when that refresh finishes.
fn finish_refresh(
    event: &network_worker::Event,
    refreshing: &mut bool,
    automatic: &mut bool,
) -> bool {
    use network_worker::Event;
    if matches!(event, Event::RefreshComplete(_)) {
        *refreshing = false;
        std::mem::take(automatic)
    } else {
        false
    }
}

fn added(n: usize) -> String {
    match n {
        0 => "No new articles".to_owned(),
        1 => "1 new article".to_owned(),
        n => format!("{n} new articles"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use feedlizard_storage::ArticleScope;

    #[test]
    fn failed_add_does_not_finish_a_queued_automatic_refresh() {
        use network_worker::Event;
        let mut refreshing = true;
        let mut automatic = true;
        let failed_add = Event::Error("Could not subscribe".into());
        finish_refresh(&failed_add, &mut refreshing, &mut automatic);
        assert!(refreshing && automatic);

        let complete = Event::RefreshComplete(Err("Offline".into()));
        assert!(finish_refresh(&complete, &mut refreshing, &mut automatic));
        assert!(!refreshing && !automatic);
    }

    #[test]
    fn automatic_refresh_follows_the_current_list() {
        let mut db = feedlizard_storage::Library::open(":memory:").unwrap();
        db.import_opml(
            include_str!("../../../fixtures/compatibility/library.opml"),
            1,
        )
        .unwrap();
        db.ingest_document(
            "https://json.example/feed.json",
            include_str!("../../../fixtures/compatibility/json-feed.json"),
            2,
        )
        .unwrap();
        let mut library = Library {
            feeds: db.list_feeds().unwrap(),
            ..Library::default()
        };
        let folder = library.feeds.iter().find_map(|f| f.folder_id).unwrap();
        let inserted = library
            .feeds
            .iter()
            .map(|f| {
                (
                    f.stable_id.clone(),
                    if f.folder_id.is_some() { 2 } else { 5 },
                )
            })
            .collect::<HashMap<_, _>>();

        library.scope = Scope::Folder(folder);
        assert!(library.record_automatic_refresh(&inserted));
        assert_eq!(library.pending, 0);
        library.scope = Scope::Feed("unrelated".into());
        assert!(!library.record_automatic_refresh(&inserted));

        library.items = db
            .article_page(ArticleScope::Library, 10, None)
            .unwrap()
            .items;
        let feed = library.items[0].feed_stable_id.clone();
        for (scope, expected) in [
            (Scope::Library, 9),
            (Scope::Unread, 9),
            (Scope::Starred, 0),
            (Scope::Folder(folder), 4),
            (Scope::Feed(feed), 5),
        ] {
            library.scope = scope;
            library.pending = 0;
            assert!(!library.record_automatic_refresh(&inserted));
            assert_eq!(library.pending, expected);
        }
        library.query = "news".into();
        library.begin_reload();
        assert!(!library.record_automatic_refresh(&inserted));
        assert_eq!(library.pending, 0);
    }

    #[test]
    fn reload_invalidates_pagination_and_pending_articles() {
        let mut library = Library {
            more: Some(PageCursor {
                before_id: "old".into(),
                before_timestamp: 10,
            }),
            pending: 3,
            loading: false,
            ..Library::default()
        };
        library.begin_reload();
        assert!(library.loading);
        assert!(library.more.is_none());
        assert_eq!(library.pending, 0);
    }
}
