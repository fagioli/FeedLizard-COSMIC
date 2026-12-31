// SPDX-License-Identifier: MPL-2.0
mod desktop;
mod dialogs;
mod discover_feeds;
mod image_worker;
mod library;
mod media;
mod network_worker;
mod nostr_worker;
mod reading;
mod reveal;
mod symbols;
mod views;
mod worker;

use cosmic::{
    Action, Application, Element, app,
    iced::{self, Limits, Size, Subscription, Task, clipboard, widget::scrollable, window},
    prelude::*,
    widget::{self, nav_bar},
};
use desktop::{Launch, Preferences};
use dialogs::{Dialogs, Msg as Dialog};
use feedlizard_integration::{IntegrationAction, IntegrationHandle};
use library::Library;
use media::Media;
use network_worker::{Command as Network, NetworkWorker};
use nostr_worker::NostrWorker;
use reading::{Msg as Read, Reading};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc;
use worker::{Command, OwnedScope as Scope, Worker};

type Job = app::Task<Message>;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|a| a.to_str())
    {
        Some(command @ ("--backup-library" | "--restore-backup")) => {
            let path = std::env::args_os().nth(2).ok_or("Specify a backup file")?;
            if std::env::args_os().len() != 3 {
                return Err("Specify exactly one backup file".into());
            }
            desktop::portable_backup(command == "--restore-backup", std::path::Path::new(&path))?;
            return Ok(());
        }
        Some("--version" | "-V") => {
            println!("FeedLizard {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("--help" | "-h") => {
            println!(
                "feedlizard [--unread | --starred | --add-feed] [FILE or URL ...]\nfeedlizard --quit\nfeedlizard --backup-library FILE\nfeedlizard --restore-backup FILE (fresh library only)"
            );
            return Ok(());
        }
        _ => (),
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let (sender, launches) = mpsc::unbounded_channel();
    let desktop::Instance::Primary(_bus) = runtime.block_on(desktop::start(sender))? else {
        return Ok(());
    };
    let preferences = Preferences::load();
    let dimension = |var, default| {
        std::env::var(var)
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .filter(|&v| v > 0)
            .map(f32::from)
            .unwrap_or(default)
    };
    let settings = app::Settings::default()
        .theme(preferences.theme())
        // X11's software renderer requires a non-alpha visual.
        .transparent(std::env::var_os("WAYLAND_DISPLAY").is_some_and(|s| !s.is_empty()))
        .size(Size::new(
            dimension("FEEDLIZARD_WINDOW_WIDTH", 1320.),
            dimension("FEEDLIZARD_WINDOW_HEIGHT", 830.),
        ))
        .size_limits(Limits::NONE.min_width(340.).min_height(320.));
    match app::run::<FeedLizard>(settings, (preferences, launches)) {
        Ok(()) => Ok(()),
        Err(iced::Error::EventLoop(cause)) => Err(format!(
            "FeedLizard couldn't connect to the display. Check your Wayland or X11 session and try again. {cause}"
        )
        .into()),
        Err(error) => Err(error.into()),
    }
}

struct FeedLizard {
    core: cosmic::Core,
    worker: Worker,
    network: NetworkWorker,
    nostr: NostrWorker,
    integration: Option<IntegrationHandle>,
    prefs: Preferences,
    dialogs: Dialogs,
    toasts: widget::Toasts<Message>,
    library: Library,
    reading: Reading,
    media: Media,
    // The compact layout shows a single pane at a time.
    morning_list: bool,
    show_reader: bool,
    saving_image: bool,
    search_id: widget::Id,
    search_focused: bool,
    startup_error: Option<String>,
    pending_downloads: std::collections::HashSet<i64>,
    retry_after: i64,
    refreshing: bool,
    automatic: bool,
    window_width: f32,
    display_scale: f32,
    logo: iced::widget::image::Handle,
}

#[derive(Debug, Clone)]
enum Message {
    Delivery(Delivery),
    Dialog(Dialog),
    Read(Read),
    Select(Scope),
    Filters,
    ToggleLayout,
    Cover(String, u32, bool),
    DisplayScale(window::Id, f32),
    RefreshFullscreen(window::Id, f32),
    CoverHidden,
    GridScrolled(f32),
    Open(String),
    ToggleRead(String),
    ToggleStar(String),
    SetLater(String, bool),
    Undo(widget::ToastId, i64),
    RetryOffline,
    AlertSent(bool),
    DayTick,
    SetStar(String, bool),
    SetRead(String, bool),
    Copy(String),
    Browse(String),
    More,
    Reload,
    Refresh(bool),
    Search(String),
    SubmitSearch,
    RestoreSelection,
    Focus(bool),
    FocusActivity,
    FocusTick,
    ReducedMotion(bool),
    Resized(window::Id),
    Surface(cosmic::surface::Action<Message>),
    TickSearch(u64),
    Shortcut(views::Shortcut),
    CloseToast(widget::ToastId),
    BrowserResult(Result<(), String>),
    ImageSaved(Result<Option<String>, String>),
    Quit,
}

// A worker response is consumed once, even if a widget clones its message.
// This also keeps decoded images and key material out of Debug output.
#[derive(Clone)]
struct Delivery(Arc<Mutex<Option<Response>>>);
impl std::fmt::Debug for Delivery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Worker reply")
    }
}

enum Response {
    Launch(Launch),
    Storage(worker::Event),
    Network(network_worker::Event),
    Backup(nostr_worker::Event),
    Image(image_worker::Event),
    Icon(image_worker::Event),
    Desktop(IntegrationAction),
}

fn listen<T: Send + 'static>(rx: mpsc::UnboundedReceiver<T>, wrap: fn(T) -> Response) -> Job {
    let stream = iced::futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|event| (event, rx))
    });
    Task::run(stream, move |event| {
        Action::App(Message::Delivery(Delivery(Arc::new(Mutex::new(Some(
            wrap(event),
        ))))))
    })
}

// Subscribe before the initial read so a desktop setting change cannot be lost.
// Older portals may only expose the GNOME animation switch.
fn motion_preference() -> impl iced::futures::Stream<Item = Message> {
    use ashpd::desktop::settings::{ReducedMotion, Settings};
    use iced::futures::{SinkExt, StreamExt};
    iced::stream::channel::<Message>(1, async |mut sender| {
        let Ok(portal) = Settings::new().await else {
            return;
        };
        let mut changes = portal.receive_setting_changed().await.ok();
        let mut previous = None;
        loop {
            let reduced = match portal.reduced_motion().await {
                Ok(value) => value == ReducedMotion::ReducedMotion,
                Err(_) => !portal
                    .read::<bool>("org.gnome.desktop.interface", "enable-animations")
                    .await
                    .unwrap_or(true),
            };
            if previous != Some(reduced) {
                if sender.send(Message::ReducedMotion(reduced)).await.is_err() {
                    break;
                }
                previous = Some(reduced);
            }
            let Some(changes) = &mut changes else { break };
            loop {
                let Some(change) = changes.next().await else {
                    return;
                };
                if matches!(change.key(), "reduced-motion" | "enable-animations") {
                    break;
                }
            }
        }
    })
}

// Recheck the queue when connectivity returns. Some desktops have no
// NetworkMonitor portal, so the bounded periodic retry remains available.
fn reconnects() -> impl iced::futures::Stream<Item = Message> {
    use iced::futures::{SinkExt, StreamExt};
    iced::stream::channel::<Message>(1, async |mut sender| {
        let Ok(portal) = ashpd::desktop::network_monitor::NetworkMonitor::new().await else {
            return;
        };
        let Ok(mut changes) = portal.receive_changed().await else {
            return;
        };
        let mut available = portal.is_available().await.unwrap_or(true);
        while changes.next().await.is_some() {
            if let Ok(connected) = portal.is_available().await {
                if connected && !available && sender.send(Message::RetryOffline).await.is_err() {
                    return;
                }
                available = connected;
            }
        }
    })
}

fn top(id: &'static str) -> Job {
    scrollable::snap_to(
        id.into(),
        scrollable::RelativeOffset {
            x: None,
            y: Some(0.),
        },
    )
}

impl cosmic::Application for FeedLizard {
    type Executor = cosmic::executor::Default;
    type Flags = (Preferences, mpsc::UnboundedReceiver<Launch>);
    type Message = Message;
    const APP_ID: &'static str = desktop::ID;

    fn core(&self) -> &cosmic::Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut cosmic::Core {
        &mut self.core
    }

    fn init(mut core: cosmic::Core, (prefs, launches): Self::Flags) -> (Self, Job) {
        // Handle F11 as Book View instead of the framework's maximize toggle.
        core.set_keyboard_nav(false);
        let path = desktop::database();
        let startup_error = path
            .parent()
            .and_then(|dir| std::fs::create_dir_all(dir).err())
            .map(|err| err.to_string());
        let (worker, storage) = Worker::start(path.clone());
        let (network, net) = NetworkWorker::start(path.clone());
        let (nostr, backup) = NostrWorker::start(path);
        let (media, images, icons) = Media::start(prefs.magazine);
        let mut reading = Reading::default();
        reading.zoom = prefs.zoom;
        reading.style = prefs.style;
        let mut app = Self {
            core,
            prefs,
            worker,
            network,
            nostr,
            integration: None,
            media,
            reading,
            library: Library::default(),
            dialogs: Dialogs::default(),
            toasts: widget::Toasts::new(Message::CloseToast),
            // A named input can lose its state during a responsive relayout.
            // Keep a stable, unique ID for keyboard focus instead.
            search_id: widget::Id::unique(),
            search_focused: false,
            morning_list: false,
            show_reader: false,
            saving_image: false,
            pending_downloads: Default::default(),
            retry_after: 0,
            refreshing: false,
            automatic: false,
            startup_error,
            window_width: 1320.,
            display_scale: 1.,
            logo: iced::widget::image::Handle::from_bytes(
                include_bytes!("../../../data/io.github.feedlizard.FeedLizard.png").as_slice(),
            ),
        };
        app.reload_all();
        if launches.is_empty() && std::env::args_os().len() == 1 {
            app.library.startup = true;
            app.worker.send(Command::RestoreSession);
        }
        let title = app
            .core
            .main_window_id()
            .map(|id| {
                Task::batch([
                    app.set_window_title("FeedLizard".into(), id),
                    window::scale_factor(id)
                        .map(move |scale| Action::App(Message::DisplayScale(id, scale))),
                ])
            })
            .unwrap_or_default();
        (
            app,
            Task::batch([
                title,
                listen(launches, Response::Launch),
                listen(storage, Response::Storage),
                listen(net, Response::Network),
                listen(backup, Response::Backup),
                listen(images, Response::Image),
                listen(icons, Response::Icon),
            ]),
        )
    }

    fn nav_model(&self) -> Option<&nav_bar::Model> {
        (self.library.ready
            && !self.reading.book
            && (!self.library.feeds.is_empty() || self.library.stats.articles > 0))
            .then_some(&self.library.nav)
    }
    fn nav_context_menu(&self) -> Option<Vec<widget::menu::Tree<Action<Message>>>> {
        Some(self.navigation_menu())
    }
    fn on_nav_select(&mut self, id: nav_bar::Id) -> Job {
        if let Some(scope) = self.library.nav.data::<Scope>(id).cloned() {
            self.select(scope)
        } else {
            Task::none()
        }
    }
    fn header_start(&self) -> Vec<Element<'_, Message>> {
        self.brand()
    }
    fn header_end(&self) -> Vec<Element<'_, Message>> {
        self.toolbar()
    }
    fn on_window_resize(&mut self, _: window::Id, w: f32, _: f32) {
        self.window_width = w / self.core.scale_factor();
    }
    fn dialog(&self) -> Option<Element<'_, Message>> {
        self.dialogs
            .view(&self.library.feeds)
            .map(|dialog| dialog.map(Message::Dialog))
    }
    fn view(&self) -> Element<'_, Message> {
        let content = widget::responsive(move |size| self.layout(size));
        widget::toaster(&self.toasts, content)
    }
    fn subscription(&self) -> Subscription<Message> {
        let keys = Subscription::batch([
            iced::event::listen_with(views::key_event),
            Subscription::run(motion_preference),
        ]);
        let keys = if self.reading.book && self.reading.focus_mode {
            Subscription::batch([
                keys,
                iced::time::every(Duration::from_millis(500)).map(|_| Message::FocusTick),
                iced::event::listen_with(|e, _, _| match e {
                    iced::Event::Mouse(iced::mouse::Event::CursorMoved { position })
                        if position.y < 85. =>
                    {
                        Some(Message::FocusActivity)
                    }
                    iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                        key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Tab),
                        ..
                    }) => Some(Message::FocusActivity),
                    _ => None,
                }),
            ])
        } else {
            keys
        };
        let keys = if self.library.scope.tracks_day() {
            Subscription::batch([
                keys,
                iced::time::every(Duration::from_secs(30)).map(|_| Message::DayTick),
            ])
        } else {
            keys
        };
        let keys = if self.prefs.retry_offline {
            Subscription::batch([
                keys,
                Subscription::run(reconnects),
                iced::time::every(Duration::from_secs(180)).map(|_| Message::RetryOffline),
            ])
        } else {
            keys
        };
        if self.prefs.refresh_minutes == 0 {
            return keys;
        }
        Subscription::batch([
            keys,
            iced::time::every(Duration::from_secs(
                u64::from(self.prefs.refresh_minutes) * 60,
            ))
            .map(|_| Message::Refresh(true)),
        ])
    }
    fn update(&mut self, message: Message) -> Job {
        match message {
            Message::Delivery(delivery) => {
                let Some(event) = delivery.0.lock().expect("worker reply").take() else {
                    return Task::none();
                };
                return match event {
                    Response::Launch(launch) => self.launch(launch),
                    Response::Desktop(action) => match action {
                        IntegrationAction::ActivateWindow(token) => {
                            Task::done(Action::Cosmic(app::Action::Activate(token)))
                        }
                        IntegrationAction::OpenFeedLizard => self.launch(Launch::Activate(None)),
                        IntegrationAction::OpenLater => {
                            let raise = self.launch(Launch::Activate(None));
                            let open = self.open_scope(Scope::Later);
                            Task::batch([raise, open])
                        }
                        IntegrationAction::OpenUnread => self.launch(Launch::Unread),
                        IntegrationAction::OpenFolder(id) => {
                            let raise = self.launch(Launch::Activate(None));
                            let open = if self.library.folders.iter().any(|folder| folder.id == id)
                            {
                                self.open_scope(Scope::Folder(id))
                            } else {
                                self.toast("This folder is no longer available.")
                            };
                            Task::batch([raise, open])
                        }
                        IntegrationAction::Refresh => self.refresh(false),
                    },
                    // Publish the bus name only once storage has opened and
                    // the initial folder list is ready to handle panel actions.
                    Response::Storage(event @ worker::Event::Navigation { .. })
                        if !self.library.ready =>
                    {
                        let (tx, actions) = mpsc::unbounded_channel();
                        self.integration =
                            feedlizard_integration::start_service(desktop::database(), tx).ok();
                        Task::batch([
                            self.storage_event(event),
                            listen(actions, Response::Desktop),
                        ])
                    }
                    Response::Storage(event) => self.storage_event(event),
                    Response::Network(event) => self.network_event(event),
                    Response::Image(event) => {
                        self.media.received(event);
                        Task::none()
                    }
                    Response::Icon(event) => {
                        self.media.icon(event, &mut self.library);
                        Task::none()
                    }
                    Response::Backup(event) => {
                        if matches!(&event, nostr_worker::Event::Synced { .. }) {
                            self.reload_all();
                        }
                        let effects = self.dialogs.nostr(event);
                        self.effects(effects)
                    }
                };
            }
            Message::Select(scope) => return self.select(scope),
            Message::Cover(url, width, lead) => self.media.cover(url, width, lead),
            Message::DisplayScale(id, scale) => {
                if self.core.main_window_id() == Some(id) && self.display_scale != scale {
                    self.display_scale = scale;
                    if self.reading.book {
                        return views::check_fullscreen(id, scale);
                    }
                }
            }
            Message::RefreshFullscreen(id, scale) => {
                // The reader may have exited Book View or moved again during the query.
                if self.core.main_window_id() == Some(id)
                    && self.reading.book
                    && self.display_scale == scale
                {
                    // COSMIC ignores a repeated fullscreen request. Send both
                    // hints together without closing or reopening the book.
                    return window::set_mode(id, window::Mode::Windowed)
                        .chain(window::set_mode(id, window::Mode::Fullscreen));
                }
            }
            Message::CoverHidden => {}
            Message::GridScrolled(y) => self.library.grid_y = y,
            Message::ToggleLayout => {
                self.library.cancel_open();
                self.library.grid_y = 0.;
                if self.library.scope == Scope::Morning {
                    self.morning_list = !self.morning_list;
                } else {
                    self.prefs.magazine = !self.prefs.magazine;
                }
                self.media
                    .change_layout(self.magazine(), &self.library.items, &self.network);
                self.search_focused = false;
                self.reading.leave_reader();
                self.show_reader = false;
                let place = self
                    .library
                    .selected
                    .as_deref()
                    .map(reveal::selection)
                    .unwrap_or_else(|| top("stories"));
                return Task::batch([
                    self.save_preferences(),
                    place,
                    widget::text_input::focus(widget::Id::new("unfocus-reader")),
                ]);
            }
            Message::Filters => {
                let folder = self.library.filter_draft();
                return self.update(Message::Dialog(Dialog::Manage(Scope::Filtered(folder))));
            }
            Message::Dialog(Dialog::Manage(Scope::Filtered(folder))) => {
                let effects = self.dialogs.open_filters(
                    folder,
                    &self.library.feeds,
                    &self.library.folders,
                    &self.library.smart,
                );
                return self.effects(effects);
            }
            Message::Search(text) => return self.search(text),
            Message::Surface(action) => return cosmic::task::message(Action::Surface(action)),
            Message::TickSearch(n) if n == self.library.search_serial => self.reload(),
            Message::TickSearch(_) => (),
            Message::SubmitSearch => return self.submit_search(),
            Message::RestoreSelection => {
                return self
                    .library
                    .selected
                    .as_deref()
                    .map(reveal::selection)
                    .unwrap_or_default();
            }
            Message::Focus(focused) => {
                self.search_focused = focused;
                if focused {
                    self.reading.leave_reader();
                }
            }
            Message::FocusActivity => {
                self.reading.focus_activity();
            }
            Message::ReducedMotion(reduced) => self.reading.reduced_motion = reduced,
            Message::FocusTick => {
                self.reading.idle();
            }
            Message::Resized(id) => {
                // Showing the sidebar can remount the entire search toolbar.
                if self.core.main_window_id() == Some(id) {
                    let scale = window::scale_factor(id)
                        .map(move |scale| Action::App(Message::DisplayScale(id, scale)));
                    if self.reading.find_focused() && !self.dialogs.is_open() {
                        return Task::batch([scale, widget::text_input::focus(reading::find_id())]);
                    }
                    if self.search_focused && !self.dialogs.is_open() {
                        return Task::batch([
                            scale,
                            widget::text_input::focus(self.search_id.clone()),
                        ]);
                    }
                    return scale;
                }
            }
            Message::Refresh(automatic) => return self.refresh(automatic),
            Message::Reload => {
                self.library.grid_y = 0.;
                self.reload();
                return top("stories");
            }
            Message::More => self.load_more(),
            Message::Open(id) => {
                if self.library.items.iter().any(|row| row.stable_id == id) {
                    self.open(id);
                }
            }
            Message::ToggleRead(id) => self.worker.send(Command::ToggleRead(id)),
            Message::Undo(toast, seq) => {
                self.toasts.remove(toast);
                self.worker.send(Command::Undo(seq));
            }
            Message::RetryOffline => {
                if self.prefs.retry_offline && self.pending_downloads.is_empty() {
                    self.worker.send(Command::RetryOffline(self.retry_after));
                }
            }
            Message::AlertSent(ok) => {
                if !ok {
                    return self.toast("Desktop notifications unavailable");
                }
            }
            Message::DayTick => {
                let day = jiff::ZonedDateTime::now().date();
                if self.library.scope.tracks_day() && day != self.library.day {
                    self.library.day = day;
                    if self.library.query.trim().is_empty() {
                        self.reload();
                    }
                }
            }
            Message::SetLater(id, save) => self.worker.send(Command::SetLater { id, save }),
            Message::ToggleStar(id) => self.worker.send(Command::ToggleStar(id)),
            Message::SetStar(id, starred) => self.worker.send(Command::SetStarred { id, starred }),
            Message::SetRead(id, read) => self.worker.send(Command::SetRead { id, read }),
            Message::Read(Read::Follow { from, target }) => {
                return self.follow_preview(&from, target.as_deref());
            }
            Message::Read(Read::SaveImage) => {
                if !self.saving_image
                    && let Some(image) = self.reading.image_to_save()
                {
                    self.saving_image = true;
                    return Task::perform(image.save(), |r| Action::App(Message::ImageSaved(r)));
                }
            }
            Message::ImageSaved(result) => {
                self.saving_image = false;
                match result {
                    Ok(None) => (),
                    Ok(Some(text)) | Err(text) => return self.toast(text),
                }
            }
            Message::Read(msg) => {
                // A click on a match arrow or the field's own clear button
                // blurs the input. Keep typing in Find after either action.
                let opening_photo = matches!(msg, Read::Photo(_));
                if opening_photo || matches!(msg, Read::PagePreview) {
                    self.library.cancel_open();
                    self.search_focused = false;
                    self.show_reader = true;
                }
                let refocus = self.reading.finding()
                    && (matches!(msg, Read::FindStep(_))
                        || matches!(&msg, Read::FindText(text) if text.is_empty()));
                let task = self.read(msg);
                if opening_photo && let Some(id) = self.reading.photo_control(None) {
                    return Task::batch([task, widget::text_input::focus(id)]);
                }
                if refocus {
                    self.reading.update(Read::FindFocus(true));
                    return Task::batch([task, widget::text_input::focus(reading::find_id())]);
                }
                return task;
            }
            Message::Dialog(Dialog::Snapshot(path)) => {
                self.worker
                    .send(Command::Snapshot(path, self.prefs.snapshot()));
            }
            Message::Dialog(Dialog::Options) => {
                self.dialogs.options(&self.prefs, &self.library.feeds);
            }
            Message::Dialog(msg) => {
                let effects = self
                    .dialogs
                    .update(msg, &self.library.feeds, &self.library.folders);
                return self.effects(effects);
            }
            Message::Copy(url) => return self.copy(url),
            Message::Browse(url) => return Self::browse(url),
            Message::BrowserResult(Err(error)) => return self.toast(error),
            Message::BrowserResult(Ok(())) => (),
            Message::Shortcut(key) => return self.shortcut(key),
            Message::CloseToast(id) => self.toasts.remove(id),
            Message::Quit => return iced::exit(),
        }
        Task::none()
    }
}

impl FeedLizard {
    pub(crate) fn open_scope(&mut self, scope: Scope) -> Job {
        if self.core.is_condensed() {
            self.core.nav_bar_set_toggled(false);
        }
        Task::batch([
            self.select(scope),
            widget::text_input::focus(widget::Id::new("unfocus-reader")),
        ])
    }

    fn launch(&mut self, action: Launch) -> Job {
        // A browser handoff is only a request for review. Canceling it
        // should leave the current article and reading mode untouched.
        let navigate = !matches!(action, Launch::Activate(_) | Launch::ReviewFeed(_));
        if navigate {
            self.library.cancel_open();
        }
        if matches!(action, Launch::Quit) {
            return iced::exit();
        }
        let mut jobs = Vec::new();
        if let Some(id) = self.core.main_window_id() {
            jobs.push(window::minimize(id, false).chain(window::gain_focus(id)));
        }
        if self.reading.book && navigate {
            jobs.push(self.read(Read::Book));
        }
        match action {
            Launch::Unread => jobs.push(self.open_scope(Scope::Unread)),
            Launch::Starred => jobs.push(self.open_scope(Scope::Starred)),
            Launch::AddFeed => jobs.push(self.update(Message::Dialog(Dialog::Add))),
            Launch::File(path) => self.worker.send(Command::OpenFile(path)),
            Launch::Subscribe(url) => self.network.send(Network::AddFeed(url)),
            Launch::ReviewFeed(url) => self.dialogs.review_feed(url),
            Launch::Activate(Some(token)) => {
                return Task::done(Action::Cosmic(app::Action::Activate(token)));
            }
            Launch::Quit | Launch::Activate(None) => (),
        }
        Task::batch(jobs)
    }

    fn magazine(&self) -> bool {
        if self.library.scope == Scope::Morning {
            !self.morning_list
        } else {
            self.prefs.magazine
        }
    }
    fn settings(&self) -> Dialog {
        Dialog::Settings {
            text_size: self.prefs.zoom,
            style: self.prefs.style,
            appearance: self.prefs.appearance,
            refresh_minutes: self.prefs.refresh_minutes,
        }
    }
    fn effects(&mut self, effects: Vec<dialogs::Effect>) -> Job {
        use dialogs::Effect;
        let mut jobs = Vec::new();
        let mut save = false;
        for effect in effects {
            match effect {
                Effect::OpenExtension(url) => jobs.push(Self::browse(url)),
                Effect::OpenFeed(id) => jobs.push(self.open_scope(Scope::Feed(id))),
                Effect::Storage(cmd) => self.worker.send(cmd),
                Effect::Network(cmd) => self.network.send(cmd),
                Effect::Nostr(cmd) => self.nostr.send(cmd),
                Effect::Task(job) => jobs.push(job.map(|msg| Action::App(Message::Dialog(msg)))),
                Effect::Toast(message) => jobs.push(self.toast(message)),
                Effect::Options(o) => {
                    self.prefs.cache_images = o.images;
                    self.prefs.retry_offline = o.retry;
                    self.prefs.favorite_alerts = o.alerts;
                    self.prefs.keywords = o.keywords;
                    self.prefs.preview = o.preview;
                    self.panel_state();
                    save = true;
                    jobs.push(self.update(Message::RetryOffline));
                }
                Effect::TextSize(value) => {
                    self.prefs.zoom = value;
                    self.reading.zoom = value;
                    save = true;
                    jobs.push(self.restore_progress());
                }
                Effect::Style(style) => {
                    self.prefs.style = style;
                    self.reading.style = style;
                    save = true;
                    jobs.push(self.restore_progress());
                }
                Effect::Appearance(value) => {
                    self.prefs.appearance = value;
                    save = true;
                    jobs.push(cosmic::command::set_theme(self.prefs.theme()));
                }
                Effect::RefreshMinutes(value) => {
                    self.prefs.refresh_minutes = value;
                    save = true;
                }
                Effect::Filter(folder) => jobs.push(self.open_scope(Scope::Filtered(folder))),
                Effect::Library => {
                    self.worker.send(Command::LoadNavigation);
                    jobs.push(self.select(Scope::Library));
                }
                Effect::Refresh => jobs.push(self.refresh(false)),
            }
        }
        if save {
            jobs.push(self.save_preferences());
        }
        Task::batch(jobs)
    }

    fn restore_progress(&self) -> Job {
        self.reading
            .scroll_progress()
            .map(|y| {
                scrollable::snap_to(
                    "article".into(),
                    scrollable::RelativeOffset {
                        x: None,
                        y: Some(y),
                    },
                )
            })
            .unwrap_or_default()
    }

    fn save_preferences(&mut self) -> Job {
        match self.prefs.save() {
            Ok(()) => Task::none(),
            Err(e) => self.toast(format!("Couldn’t save preferences. {e}")),
        }
    }

    fn read(&mut self, message: Read) -> Job {
        use reading::Effect;
        let message = if let Read::Viewport(session, view) = message {
            if let Some(job) = self.reading.reflow(&session, view) {
                return job.map(move |progress| {
                    Action::App(Message::Read(Read::Progress(session.clone(), progress)))
                });
            }
            Read::Progress(session, view.relative_offset().y)
        } else {
            message
        };
        let before = self.reading.position();
        let effect = self.reading.update(message);
        let (full_text, position) = self.reading.position();
        if (before.0 != full_text || before.1.paged != position.paged)
            && self.show_reader
            && self.reading.article.is_some()
        {
            self.worker.send(Command::Session(self.session(true)));
        }
        if before.0 == full_text
            && before.1 != position
            && let Some(article) = &self.reading.article
        {
            if let Some(item) = self
                .library
                .items
                .iter_mut()
                .find(|i| i.stable_id == article.stable_id)
            {
                // Keep the selected row stable until the next visit to this list.
                item.resume = (self.library.scope == Scope::Continue
                    || position.progress > 0. && position.progress < 1.)
                    .then(|| feedlizard_storage::ResumePoint::new(position.progress, full_text));
            }
            self.worker.send(Command::SavePosition {
                id: article.stable_id.clone(),
                full_text,
                position,
            });
        }
        match effect {
            Effect::None => (),
            Effect::OfferJumpUndo(id) => {
                return Task::perform(
                    async { tokio::time::sleep(Duration::from_secs(10)).await },
                    move |_| Action::App(Message::Read(Read::ExpireJump(id))),
                );
            }
            Effect::WaitForFind(query) => {
                return Task::perform(
                    async { tokio::time::sleep(Duration::from_millis(110)).await },
                    move |_| Action::App(Message::Read(Read::FindReady(query))),
                );
            }
            Effect::FocusFind => {
                self.library.cancel_open();
                self.search_focused = false;
                self.show_reader = true;
                return widget::text_input::focus(reading::find_id())
                    .chain(widget::text_input::select_all(reading::find_id()));
            }
            Effect::RevealSection(index) => {
                self.library.cancel_open();
                return reveal::section(index);
            }
            Effect::LocateHeading => {
                return self
                    .reading
                    .locate_heading()
                    .map(|msg| Action::App(Message::Read(msg)));
            }
            Effect::Preferences => return self.update(Message::Dialog(self.settings())),
            Effect::Back => {
                self.library.cancel_open();
                self.remember_list();
                self.show_reader = false;
                self.search_focused = false;
                return self.update(Message::RestoreSelection);
            }
            Effect::Read => {
                if let Some(a) = &self.reading.article {
                    self.worker.send(Command::ToggleRead(a.stable_id.clone()));
                }
            }
            Effect::Later => {
                if let Some(a) = &self.reading.article {
                    self.worker.send(Command::SetLater {
                        id: a.stable_id.clone(),
                        save: a.later_id.is_none(),
                    });
                }
            }
            Effect::Star => {
                if let Some(a) = &self.reading.article {
                    self.worker.send(Command::ToggleStar(a.stable_id.clone()));
                }
            }
            Effect::Copy(url) => return self.copy(url),
            Effect::Open(url) => return Self::browse(url),
            Effect::Extract { id, url } => self.network.send(Network::ExtractArticle {
                article_id: id,
                url,
            }),
            Effect::Fullscreen(on) => {
                if !on {
                    self.library.cancel_open();
                }
                self.core.window.show_headerbar = !on;
                self.show_reader = true;
                if let Some(id) = self.core.main_window_id() {
                    let mode = if on {
                        window::Mode::Fullscreen
                    } else {
                        window::Mode::Windowed
                    };
                    // Rebuild the navigation and reveal the selected row after
                    // the window switches modes, even without a resize event.
                    let mode = window::set_mode(id, mode);
                    if on {
                        return mode;
                    }
                    return mode
                        .chain(window::size(id).map(|_| Action::App(Message::RestoreSelection)));
                }
            }
            Effect::DocumentChanged => {
                self.media.load_article(&self.reading);
                return self.restore_progress();
            }
            Effect::ScrollBy(y) => {
                return scrollable::scroll_by(
                    "article".into(),
                    scrollable::AbsoluteOffset { x: 0., y },
                );
            }
            Effect::ScrollTo(y) => {
                return scrollable::snap_to(
                    "article".into(),
                    scrollable::RelativeOffset {
                        x: None,
                        y: Some(y),
                    },
                );
            }
            Effect::SaveZoom(value) => {
                self.prefs.zoom = value;
                return Task::batch([self.restore_progress(), self.save_preferences()]);
            }
        }
        Task::none()
    }

    fn browse(url: String) -> Job {
        Task::perform(desktop::open_link(url), |res| {
            Action::App(Message::BrowserResult(res))
        })
    }
    fn copy(&mut self, url: String) -> Job {
        Task::batch([clipboard::write(url), self.toast("Link copied")])
    }
    fn panel_state(&self) {
        if let Some(i) = &self.integration {
            i.panel(self.prefs.preview, self.refreshing);
        }
    }
    fn toast(&mut self, text: impl Into<String>) -> Job {
        self.toasts.push(widget::Toast::new(text)).map(Action::App)
    }
}
