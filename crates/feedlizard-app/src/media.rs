//! Keep list previews, article images and site icons separate. Dropping a
//! pane also drops its decoded textures. The worker retains the disk cache.
use crate::{
    desktop,
    image_worker::{Event, ImageWorker},
    library::Library,
    network_worker::{Command, NetworkWorker},
    reading::Reading,
};
use cosmic::{iced::widget::image::Handle, widget::icon};
use feedlizard_image::{Fit, Request};
use feedlizard_storage::{ArticleListItem, FeedRecord};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use tokio::sync::mpsc::UnboundedReceiver;
use url::Url;

pub struct Media {
    images: ImageWorker,
    icons: ImageWorker,
    active: HashSet<String>,
    shown: HashSet<String>,
    requested: HashSet<String>,
    icon_requests: HashSet<String>,
    pub thumbnails: HashMap<String, Handle>,
    pub article: HashMap<String, Handle>,
    pub sites: HashMap<String, icon::Icon>,
}
impl Media {
    pub fn start() -> (Self, UnboundedReceiver<Event>, UnboundedReceiver<Event>) {
        let dir = desktop::image_cache();
        let (images, events) = ImageWorker::start(dir.clone());
        let (icons, icon_events) =
            ImageWorker::start_with_options(dir.join("feed-icons"), 6, Duration::from_secs(6));
        (
            Self {
                images,
                icons,
                active: HashSet::new(),
                shown: HashSet::new(),
                requested: HashSet::new(),
                icon_requests: HashSet::new(),
                thumbnails: HashMap::new(),
                article: HashMap::new(),
                sites: HashMap::new(),
            },
            events,
            icon_events,
        )
    }

    pub fn load_list(&mut self, items: &[ArticleListItem], append: bool, network: &NetworkWorker) {
        if !append {
            self.images.clear_thumbnail_queue();
            self.shown.clear();
            let keep = items
                .iter()
                .filter_map(|i| i.thumbnail_url.as_ref())
                .collect::<HashSet<_>>();
            self.thumbnails.retain(|url, _| keep.contains(url));
        }
        let mut candidates = Vec::new();
        for item in items {
            if let Some(url) = &item.thumbnail_url {
                self.thumbnail(url);
            } else if candidates.len() < 24
                && let Some(url) = &item.article_url
                && self.requested.insert(item.stable_id.clone())
            {
                candidates.push((item.stable_id.clone(), url.clone()));
            }
        }
        if self.requested.len() > 4096 {
            self.requested.clear();
        }
        if !candidates.is_empty() {
            network.send(Command::DiscoverArticleImages(candidates));
        }
    }

    pub fn thumbnail(&mut self, url: &str) {
        if self.shown.insert(url.to_owned()) && !self.thumbnails.contains_key(url) {
            self.images.load(Request {
                url: url.to_owned(),
                width: 184,
                height: 132,
                fit: Fit::Cover,
            });
        }
    }

    pub fn load_article(&mut self, reading: &Reading) {
        self.images.clear_reader_queue();
        let urls = reading.image_urls();
        self.active = urls.iter().cloned().collect();
        self.article.retain(|url, _| self.active.contains(url));
        for url in urls {
            if !self.article.contains_key(&url) {
                self.images.load_reader(Request {
                    url,
                    width: 1200,
                    height: 1000,
                    fit: Fit::Contain,
                });
            }
        }
    }

    pub fn received(&mut self, event: Event) {
        match event {
            Event::Loaded { request, image } => {
                let map = match request.fit {
                    Fit::Cover if self.shown.contains(&request.url) => &mut self.thumbnails,
                    Fit::Contain if self.active.contains(&request.url) => &mut self.article,
                    _ => return,
                };
                map.insert(
                    request.url,
                    Handle::from_rgba(image.width, image.height, image.rgba),
                );
            }
            Event::Failed { request } => {
                self.shown.remove(&request.url);
            }
        }
    }

    pub fn load_icons(&mut self, feeds: &[FeedRecord], network: &NetworkWorker) {
        let mut candidates = vec![];
        let mut keep = HashSet::new();
        for feed in feeds {
            if let Some(url) = site_icon(feed) {
                keep.insert(url.clone());
                if self.icon_requests.insert(url.clone()) {
                    self.icons.load(Request {
                        url,
                        width: 44,
                        height: 44,
                        fit: Fit::Cover,
                    });
                    if feed.favicon_url.is_none()
                        && feed.feed_image_url.is_none()
                        && let Some(site) = &feed.site_url
                        && candidates.len() < 100
                    {
                        candidates.push((feed.stable_id.clone(), site.clone()));
                    }
                }
            }
        }
        self.sites.retain(|url, _| keep.contains(url));
        self.icon_requests.retain(|url| keep.contains(url));
        if !candidates.is_empty() {
            network.send(Command::DiscoverFavicons(candidates));
        }
    }

    pub fn icon(&mut self, event: Event, library: &mut Library) {
        if let Event::Loaded { request, image } = event
            && self.icon_requests.contains(&request.url)
        {
            let icon = icon::from_raster_pixels(image.width, image.height, image.rgba)
                .icon()
                .size(18);
            if let Some(rows) = library.icon_rows.get(&request.url) {
                for &id in rows {
                    library.nav.icon_set(id, icon.clone());
                }
            }
            self.sites.insert(request.url, icon);
        }
    }
}

pub fn site_icon(feed: &FeedRecord) -> Option<String> {
    feed.favicon_url
        .clone()
        .or_else(|| feed.feed_image_url.clone())
        .or_else(|| {
            let url = Url::parse(feed.site_url.as_deref()?).ok()?;
            if !matches!(url.scheme(), "http" | "https") {
                return None;
            }
            url.join("/favicon.ico").ok().map(Into::into)
        })
}
