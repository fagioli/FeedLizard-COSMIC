//! Keep list previews, article images and site icons separate. Only the bounded
//! magazine cache keeps decoded covers when switching between feeds.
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
    collections::{HashMap, HashSet, VecDeque},
    time::Duration,
};
use tokio::sync::mpsc::UnboundedReceiver;
use url::Url;

const LIST_WIDTH: u32 = 184;

// Keep small cards close to their physical pixel size. Oversized covers
// otherwise get downsampled on the rendering thread, including on scroll.
pub fn cover_width(height: u16, scale: f32) -> u32 {
    let pixels = (f32::from(height) * scale * 640. / 335.).ceil() as u32;
    pixels.clamp(256, 640).next_multiple_of(32)
}
// At most 32 decoded magazine covers (roughly 26 MiB of RGBA data).
const MAX_COVERS: usize = 32;

fn touch_cover(recent: &mut VecDeque<String>, url: &str) -> Option<String> {
    recent.retain(|key| key != url);
    recent.push_back(url.to_owned());
    if recent.len() > MAX_COVERS {
        recent.pop_front()
    } else {
        None
    }
}

pub struct Media {
    magazine: bool,
    recent: VecDeque<String>,
    images: ImageWorker,
    icons: ImageWorker,
    active: HashSet<String>,
    shown: HashMap<String, (u32, Fit)>,
    requested: HashSet<String>,
    icon_requests: HashSet<String>,
    pub thumbnails: HashMap<String, Handle>,
    pub article: HashMap<String, Handle>,
    pub sites: HashMap<String, icon::Icon>,
}
impl Media {
    pub fn start(magazine: bool) -> (Self, UnboundedReceiver<Event>, UnboundedReceiver<Event>) {
        let dir = desktop::image_cache();
        let (images, events) = ImageWorker::start(dir.clone());
        let (icons, icon_events) =
            ImageWorker::start_with_options(dir.join("feed-icons"), 6, Duration::from_secs(6));
        (
            Self {
                images,
                icons,
                magazine,
                recent: VecDeque::new(),
                active: HashSet::new(),
                shown: HashMap::new(),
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

    pub fn change_layout(
        &mut self,
        magazine: bool,
        items: &[ArticleListItem],
        network: &NetworkWorker,
    ) {
        self.magazine = magazine;
        self.thumbnails.clear();
        self.recent.clear();
        self.images.clear_thumbnail_queue();
        self.shown.clear();
        self.load_list(items, false, network);
    }

    // Also reserve the first frame, before the sensor requests the image.
    // A failed request leaves the recent list intact but clears shown.
    pub fn cover_pending(&self, url: &str) -> bool {
        self.shown.contains_key(url) || !self.recent.iter().any(|key| key == url)
    }

    // Sensors only request art for cards near the viewport. A bounded working
    // set prevents paginating through a large library from retaining every cover.
    pub fn cover(&mut self, url: String, width: u32, lead: bool) {
        if !self.magazine {
            return;
        }
        if let Some(old) = touch_cover(&mut self.recent, &url) {
            self.shown.remove(&old);
            self.thumbnails.remove(&old);
            self.images.cancel_thumbnail(old);
        }
        // Promote a small card to a lead or a HiDPI cover in place. A URL
        // shared by several articles only needs its largest visible size.
        // Crop only the small cards. Preserve the original composition
        // when a thumbnail is promoted to the lead story.
        let (current, previous) = self.shown.get(&url).copied().unwrap_or((0, Fit::Cover));
        let fit = if lead || previous == Fit::Contain {
            Fit::Contain
        } else {
            Fit::Cover
        };
        if current >= width && previous == fit {
            return;
        }
        let width = width.max(current);
        if self.shown.insert(url.clone(), (width, fit)).is_some() {
            self.images.cancel_thumbnail(url.clone());
        }
        self.images.load(Request {
            url,
            width,
            height: (width * 335 + 320) / 640,
            fit,
        });
    }

    pub fn load_list(&mut self, items: &[ArticleListItem], append: bool, network: &NetworkWorker) {
        if !append && self.magazine {
            // Drop queued work for feeds we left. A reader request or a cover
            // already decoded for a recent feed is still useful on return.
            let keep = items
                .iter()
                .filter_map(|item| item.thumbnail_url.as_ref())
                .collect::<HashSet<_>>();
            self.shown.retain(|url, _| {
                if self.thumbnails.contains_key(url) || keep.contains(url) {
                    true
                } else {
                    self.images.cancel_thumbnail(url.clone());
                    false
                }
            });
            // Sensors have the final card dimensions and start the first
            // visible requests together, without holding up headline layout.
        } else if !append {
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
            } else if item.later != Some(true)
                && candidates.len() < 24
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
        if !self.magazine
            && self
                .shown
                .insert(url.to_owned(), (LIST_WIDTH, Fit::Cover))
                .is_none()
            && !self.thumbnails.contains_key(url)
        {
            self.images.load(Request {
                url: url.to_owned(),
                width: LIST_WIDTH,
                height: 132,
                fit: Fit::Cover,
            });
        }
    }

    pub fn prefetch(&self, doc: &feedlizard_reader::Document) {
        for url in doc
            .blocks
            .iter()
            .filter_map(|b| {
                if let feedlizard_reader::Block::Image { url, .. } = b {
                    Some(url)
                } else {
                    None
                }
            })
            .take(8)
        {
            self.images.load(Request {
                url: url.clone(),
                width: 1200,
                height: 1000,
                fit: Fit::Contain,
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
                    _ if self.shown.get(&request.url) == Some(&(request.width, request.fit)) => {
                        &mut self.thumbnails
                    }
                    Fit::Contain if self.active.contains(&request.url) => &mut self.article,
                    _ => return,
                };
                map.insert(
                    request.url,
                    Handle::from_rgba(image.width, image.height, image.rgba),
                );
            }
            Event::Failed { request } => {
                if self.shown.get(&request.url) == Some(&(request.width, request.fit)) {
                    self.shown.remove(&request.url);
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_track_pixel_density_and_stay_within_budget() {
        assert_eq!(cover_width(158, 1.), 320);
        assert_eq!(cover_width(158, 2.), 608);
        assert_eq!(cover_width(253, 1.), 512);
        assert_eq!(cover_width(322, 2.), 640);
        assert!(cover_width(124, 1.) > LIST_WIDTH);
    }

    #[test]
    fn cover_cache_keeps_revisited_images_and_accepts_evicted_ones() {
        let mut recent = VecDeque::new();
        for i in 0..MAX_COVERS {
            assert_eq!(touch_cover(&mut recent, &i.to_string()), None);
        }
        assert_eq!(touch_cover(&mut recent, "0"), None);
        assert_eq!(touch_cover(&mut recent, "next").as_deref(), Some("1"));
        assert_eq!(touch_cover(&mut recent, "1").as_deref(), Some("2"));
        assert_eq!(recent.len(), MAX_COVERS);
    }
}
