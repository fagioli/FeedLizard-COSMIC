use feedlizard_image::{DecodedImage, ImageLoader, Request};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use tokio::{sync::mpsc as mailbox, task::JoinSet};

const TRANSIENT_FAILURE_BACKOFF: Duration = Duration::from_secs(5 * 60);
const PERSISTENT_FAILURE_BACKOFF: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Copy)]
struct FailureState {
    retry_at: Instant,
}

#[derive(Default)]
struct FailureCache {
    entries: HashMap<String, FailureState>,
}

impl FailureCache {
    fn permits(&mut self, url: &str, now: Instant) -> bool {
        match self.entries.get(url) {
            Some(failure) if now < failure.retry_at => false,
            Some(_) => {
                self.entries.remove(url);
                true
            }
            None => true,
        }
    }

    fn record(&mut self, url: String, retry_at: Instant) {
        if self.entries.len() >= 4096 {
            let now = Instant::now();
            self.entries.retain(|_, state| state.retry_at > now);
            if self.entries.len() >= 4096 {
                self.entries.clear();
            }
        }
        self.entries.insert(url, FailureState { retry_at });
    }

    fn clear(&mut self, url: &str) {
        self.entries.remove(url);
    }
}

pub enum Event {
    Loaded {
        request: Request,
        image: DecodedImage,
    },
    Failed {
        request: Request,
    },
}

enum Command {
    Thumbnail(Request),
    Reader(Request),
    ClearReader,
    ClearThumbnails,
    CancelThumbnail(String),
}

#[derive(Default)]
struct Queue {
    reader: VecDeque<Request>,
    thumbnails: VecDeque<Request>,
    pending: HashSet<Request>,
    active_urls: HashSet<String>,
}

impl Queue {
    fn apply(&mut self, command: Command) {
        match command {
            Command::Reader(request) => {
                if self.pending.insert(request.clone()) {
                    self.reader.push_back(request);
                }
            }
            Command::Thumbnail(request) => {
                if self.pending.insert(request.clone()) {
                    self.thumbnails.push_back(request);
                }
            }
            Command::ClearReader => {
                for request in self.reader.drain(..) {
                    self.pending.remove(&request);
                }
            }
            Command::CancelThumbnail(url) => {
                self.thumbnails.retain(|request| {
                    if request.url == url {
                        self.pending.remove(request);
                        false
                    } else {
                        true
                    }
                });
            }
            Command::ClearThumbnails => {
                for request in self.thumbnails.drain(..) {
                    self.pending.remove(&request);
                }
            }
        }
    }

    fn next(&mut self, limit: usize) -> Option<Request> {
        // Leave one additional slot for the article the user just opened,
        // even when every thumbnail is waiting for a slow server.
        if self.active_urls.len() > limit {
            return None;
        }
        // Different sizes of the same image reuse the first download on disk.
        let ready = |request: &Request| !self.active_urls.contains(&request.url);
        let request = if let Some(index) = self.reader.iter().position(ready) {
            self.reader.remove(index)?
        } else if self.active_urls.len() < limit {
            let index = self.thumbnails.iter().position(ready)?;
            self.thumbnails.remove(index)?
        } else {
            return None;
        };
        self.active_urls.insert(request.url.clone());
        Some(request)
    }

    fn finish(&mut self, request: &Request) {
        self.pending.remove(request);
        self.active_urls.remove(&request.url);
    }
}

#[derive(Clone)]
pub struct ImageWorker {
    sender: mailbox::UnboundedSender<Command>,
}

impl ImageWorker {
    pub fn start(cache_directory: PathBuf) -> (Self, mailbox::UnboundedReceiver<Event>) {
        Self::start_with_options(cache_directory, 4, Duration::from_secs(25))
    }

    pub fn start_with_options(
        cache_directory: PathBuf,
        worker_count: usize,
        timeout: Duration,
    ) -> (Self, mailbox::UnboundedReceiver<Event>) {
        let (sender, requests) = mailbox::unbounded_channel();
        let (events, receiver) = mailbox::unbounded_channel();
        thread::Builder::new()
            .name("feedlizard-images".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("image runtime starts");
                let Ok(loader) = ImageLoader::new_with_timeout(cache_directory, timeout) else {
                    return;
                };
                runtime.block_on(run(loader, worker_count.clamp(1, 12), requests, events));
            })
            .expect("image worker starts");
        (Self { sender }, receiver)
    }

    pub fn load(&self, request: Request) {
        let _ = self.sender.send(Command::Thumbnail(request));
    }

    pub fn load_reader(&self, request: Request) {
        let _ = self.sender.send(Command::Reader(request));
    }

    pub fn clear_reader_queue(&self) {
        let _ = self.sender.send(Command::ClearReader);
    }

    pub fn cancel_thumbnail(&self, url: String) {
        let _ = self.sender.send(Command::CancelThumbnail(url));
    }

    pub fn clear_thumbnail_queue(&self) {
        let _ = self.sender.send(Command::ClearThumbnails);
    }
}

async fn run(
    loader: ImageLoader,
    limit: usize,
    mut requests: mailbox::UnboundedReceiver<Command>,
    events: mailbox::UnboundedSender<Event>,
) {
    let mut queue = Queue::default();
    let mut failures = FailureCache::default();
    let mut loads = JoinSet::new();
    let mut active = HashMap::new();
    loop {
        tokio::select! {
            command = requests.recv() => {
                let Some(command) = command else { break };
                queue.apply(command);
            }
            Some(completed) = loads.join_next_with_id(), if !loads.is_empty() => {
                let (id, result) = match completed {
                    Ok(pair) => pair,
                    Err(error) => (error.id(), Err(feedlizard_image::ImageError::Unsupported)),
                };
                let request = active.remove(&id).expect("tracked image request");
                queue.finish(&request);
                let event = match result {
                    Ok(image) => {
                        failures.clear(&request.url);
                        Event::Loaded { request, image }
                    }
                    Err(error) => {
                        failures.record(request.url.clone(), Instant::now() + failure_backoff(&error));
                        Event::Failed { request }
                    }
                };
                if events.send(event).is_err() {
                    break;
                }
            }
        }
        while let Some(request) = queue.next(limit) {
            if !failures.permits(&request.url, Instant::now()) {
                queue.finish(&request);
                let _ = events.send(Event::Failed { request });
                continue;
            }
            let loader = loader.clone();
            let task_request = request.clone();
            let task = loads.spawn(async move { loader.load(&task_request).await });
            active.insert(task.id(), request);
        }
    }
}

fn failure_backoff(error: &feedlizard_image::ImageError) -> Duration {
    match error {
        feedlizard_image::ImageError::Network(_)
        | feedlizard_image::ImageError::HttpStatus(408 | 429 | 500..=599)
        | feedlizard_image::ImageError::Cache(_) => TRANSIENT_FAILURE_BACKOFF,
        feedlizard_image::ImageError::InvalidUrl
        | feedlizard_image::ImageError::HttpStatus(_)
        | feedlizard_image::ImageError::TooLarge
        | feedlizard_image::ImageError::Unsupported => PERSISTENT_FAILURE_BACKOFF,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use feedlizard_image::ImageError;

    fn request(name: &str, width: u32) -> Request {
        Request {
            url: format!("https://example.com/{name}"),
            width,
            height: 64,
            fit: feedlizard_image::Fit::Contain,
        }
    }

    #[test]
    fn open_article_bypasses_a_saturated_thumbnail_queue() {
        let mut queue = Queue::default();
        let first = request("first", 96);
        let second = request("second", 96);
        let hero = request("hero", 1200);
        queue.apply(Command::Thumbnail(first.clone()));
        queue.apply(Command::Thumbnail(second.clone()));
        assert_eq!(queue.next(1), Some(first.clone()));
        assert_eq!(queue.next(1), None);
        queue.apply(Command::Reader(hero.clone()));
        assert_eq!(queue.next(1), Some(hero.clone()));
        queue.finish(&hero);
        queue.finish(&first);
        assert_eq!(queue.next(1), Some(second));
    }

    #[test]
    fn skips_stale_work_and_serializes_sizes_of_the_same_url() {
        let mut queue = Queue::default();
        let thumb = request("same", 96);
        let hero = request("same", 1200);
        queue.apply(Command::Thumbnail(thumb.clone()));
        assert_eq!(queue.next(4), Some(thumb.clone()));
        queue.apply(Command::Reader(hero.clone()));
        queue.apply(Command::Reader(hero.clone()));
        assert_eq!(queue.next(4), None);
        queue.apply(Command::ClearReader);
        queue.apply(Command::Thumbnail(request("other", 96)));
        queue.apply(Command::ClearThumbnails);
        queue.finish(&thumb);
        assert_eq!(queue.next(4), None);
        queue.apply(Command::Reader(hero.clone()));
        assert_eq!(queue.next(4), Some(hero));
    }

    #[test]
    fn abandoning_a_cover_skips_queued_work_but_preserves_reader_and_retry() {
        let mut queue = Queue::default();
        let cover = request("old-feed", 640);
        let reader = request("old-feed", 1200);
        let next = request("new-feed", 640);
        queue.apply(Command::Thumbnail(cover.clone()));
        queue.apply(Command::Reader(reader.clone()));
        queue.apply(Command::Thumbnail(next.clone()));
        queue.apply(Command::CancelThumbnail(cover.url.clone()));
        assert_eq!(queue.next(1), Some(reader.clone()));
        queue.finish(&reader);
        assert_eq!(queue.next(1), Some(next.clone()));
        queue.finish(&next);
        assert_eq!(queue.next(1), None);
        queue.apply(Command::Thumbnail(cover.clone()));
        assert_eq!(queue.next(1), Some(cover));
    }

    #[test]
    fn suppresses_failed_url_until_retry_deadline() {
        let now = Instant::now();
        let mut failures = FailureCache::default();
        failures.record(
            "https://example.com/icon.png".into(),
            now + Duration::from_secs(60),
        );

        assert!(!failures.permits("https://example.com/icon.png", now));
        assert!(failures.permits(
            "https://example.com/icon.png",
            now + Duration::from_secs(60)
        ));
        assert!(failures.permits("https://example.com/icon.png", now));
    }

    #[test]
    fn failure_cache_is_scoped_by_url_and_can_be_cleared() {
        let now = Instant::now();
        let mut failures = FailureCache::default();
        failures.record(
            "https://example.com/a.png".into(),
            now + Duration::from_secs(60),
        );

        assert!(failures.permits("https://example.com/b.png", now));
        failures.clear("https://example.com/a.png");
        assert!(failures.permits("https://example.com/a.png", now));
    }

    #[test]
    fn persistent_http_failures_back_off_longer_than_transient_failures() {
        assert_eq!(
            failure_backoff(&ImageError::HttpStatus(403)),
            PERSISTENT_FAILURE_BACKOFF
        );
        assert_eq!(
            failure_backoff(&ImageError::HttpStatus(404)),
            PERSISTENT_FAILURE_BACKOFF
        );
        assert_eq!(
            failure_backoff(&ImageError::HttpStatus(503)),
            TRANSIENT_FAILURE_BACKOFF
        );
        assert_eq!(
            failure_backoff(&ImageError::Network("offline".into())),
            TRANSIENT_FAILURE_BACKOFF
        );
    }
}
