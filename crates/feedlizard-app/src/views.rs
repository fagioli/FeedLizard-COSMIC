// SPDX-License-Identifier: MPL-2.0
mod edition;
mod magazine;
use super::*;
use cosmic::iced::{
    Alignment,
    Length::Fill,
    keyboard::{self, Key, Modifiers, key::Named},
};
use cosmic::widget::{button, icon, menu, text};
use cosmic::{font, theme};
pub use edition::group_edition;
use feedlizard_storage::ArticleListItem;
use jiff::{Timestamp, tz::TimeZone};
use std::collections::HashMap;

// Resolve a menu action to a stable ID as soon as the menu is built.
// Refreshes can reorder both feeds and articles while a menu is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavAction<'a> {
    Manage(&'a Scope),
    Mark(&'a Scope),
    Remove(&'a str),
    Unstar,
    Add,
    Folder,
}
impl menu::Action for NavAction<'_> {
    type Message = Action<Message>;
    fn message(&self) -> Self::Message {
        Action::App(Message::Dialog(match *self {
            Self::Manage(scope) => Dialog::Manage(scope.clone()),
            Self::Mark(scope) => Dialog::MarkRead(scope.clone()),
            Self::Remove(id) => Dialog::Unsubscribe(id.to_string()),
            Self::Unstar => Dialog::UnstarAll,
            Self::Add => Dialog::Add,
            Self::Folder => Dialog::NewFolder,
        }))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StoryAction<'a> {
    Read(&'a str, bool),
    Star(&'a str, bool),
    Later(&'a str, bool),
    Copy(&'a str),
    Browse(&'a str),
}
impl menu::Action for StoryAction<'_> {
    type Message = Message;
    fn message(&self) -> Message {
        match *self {
            Self::Later(id, state) => Message::SetLater(id.into(), state),
            Self::Star(id, state) => Message::SetStar(id.into(), state),
            Self::Read(id, state) => Message::SetRead(id.into(), state),
            Self::Copy(url) => Message::Copy(url.into()),
            Self::Browse(url) => Message::Browse(url.into()),
        }
    }
}

fn accessible_story(item: &ArticleListItem) -> String {
    let mut labels = vec![
        item.feed_name.clone(),
        if item.is_unread { "Unread" } else { "Read" }.to_owned(),
    ];
    if item.is_starred {
        labels.push("Starred".into())
    }
    if item.later.is_some() {
        labels.push("Read Later".into())
    }
    if let Some(pos) = item.resume {
        labels.push(format!("{} percent read", pos.percent))
    }
    labels.join(", ")
}
fn story_menu(item: &ArticleListItem) -> Vec<menu::Tree<Message>> {
    use menu::Item::{Button, Divider};
    let mut entries = vec![
        Button(
            if item.is_unread {
                "Mark as read"
            } else {
                "Mark as unread"
            },
            None,
            StoryAction::Read(&item.stable_id, item.is_unread),
        ),
        Button(
            if item.is_starred {
                "Remove star"
            } else {
                "Star article"
            },
            None,
            StoryAction::Star(&item.stable_id, !item.is_starred),
        ),
        Button(
            if item.later.is_some() {
                "Remove from Read Later"
            } else {
                "Save to Read Later"
            },
            None,
            StoryAction::Later(&item.stable_id, item.later.is_none()),
        ),
    ];
    if let Some(url) = item.article_url.as_deref() {
        entries.extend([
            Divider,
            Button("Open in browser", None, StoryAction::Browse(url)),
            Button("Copy link", None, StoryAction::Copy(url)),
        ]);
    }
    menu::items(&HashMap::new(), entries)
}

fn action(icon_name: &'static str, tip: &'static str, msg: Message) -> Element<'static, Message> {
    button::icon(crate::symbols::symbol(icon_name))
        .name(tip)
        .tooltip(tip)
        .on_press(msg)
        .into()
}

fn date(timestamp: Option<i64>) -> String {
    timestamp
        .and_then(|t| Timestamp::from_second(t).ok())
        .map(|t| {
            t.to_zoned_datetime(TimeZone::system())
                .strftime("%b %-d")
                .to_string()
        })
        .unwrap_or_default()
}

impl FeedLizard {
    pub fn brand(&self) -> Vec<Element<'_, Message>> {
        if self.window_width < 420. {
            return vec![];
        }
        let mut row = widget::Row::new()
            .align_y(Alignment::Center)
            .spacing(9)
            .push(widget::image(self.logo.clone()).width(26).height(26));
        if self.window_width >= 510. {
            row = row.push(text::heading("FeedLizard"));
        }
        vec![row.into()]
    }
    pub fn toolbar(&self) -> Vec<Element<'_, Message>> {
        let mut actions = vec![];
        if !(self.library.feeds.is_empty() && self.library.stats.articles == 0) {
            if self.window_width >= 540. {
                actions.push(action(
                    "folder-new-symbolic",
                    "New folder",
                    Message::Dialog(Dialog::NewFolder),
                ));
                actions.push(action(
                    "discover-symbolic",
                    "Discover feeds  (Ctrl+D)",
                    Message::Dialog(Dialog::Discover),
                ));
            }
            actions.push(action(
                "list-add-symbolic",
                "Add a feed  (Ctrl+N)",
                Message::Dialog(Dialog::Add),
            ));
        }
        if self.window_width >= 700. {
            actions.push(action(
                "input-keyboard-symbolic",
                "Keyboard shortcuts  (?)",
                Message::Dialog(Dialog::Shortcuts),
            ));
        }
        actions.push(action(
            "preferences-system-symbolic",
            "Preferences  (Ctrl+,)",
            Message::Dialog(self.settings()),
        ));
        actions
    }

    pub fn navigation_menu(&self) -> Vec<menu::Tree<Action<Message>>> {
        use menu::Item::Button;
        menu::nav_context(
            &HashMap::new(),
            self.library
                .nav
                .iter()
                .map(|id| {
                    let mut items = vec![];
                    let Some(scope) = self.library.nav.data::<Scope>(id) else {
                        return items;
                    };
                    match scope {
                        Scope::Feed(_) => {
                            items.push(Button("Manage feed…", None, NavAction::Manage(scope)))
                        }
                        Scope::Filtered(_) => {
                            items.push(Button("Edit smart folder…", None, NavAction::Manage(scope)))
                        }
                        Scope::Folder(_) => {
                            items.push(Button("Edit folder…", None, NavAction::Manage(scope)))
                        }
                        _ => {}
                    }
                    if scope == &Scope::Starred {
                        items.push(Button("Remove all stars…", None, NavAction::Unstar));
                    } else if !matches!(scope, Scope::Continue | Scope::History) {
                        items.push(Button("Mark all as read…", None, NavAction::Mark(scope)));
                    }
                    if let Scope::Feed(id) = scope {
                        items.push(Button("Unsubscribe…", None, NavAction::Remove(id)));
                    } else {
                        items.push(Button("Add a feed…", None, NavAction::Add));
                        items.push(Button("New folder…", None, NavAction::Folder));
                    }
                    items
                })
                .collect(),
        )
    }
    pub fn layout(&self, size: Size) -> Element<'_, Message> {
        if let Some(error) = &self.startup_error {
            return widget::container(
                widget::Column::new()
                    .spacing(16)
                    .max_width(440)
                    .push(text::title3("Couldn’t open your library"))
                    .push(text::body(error.as_str()))
                    .push(button::standard("Quit").on_press(Message::Quit)),
            )
            .padding(24)
            .center(Fill)
            .into();
        }
        if !self.library.ready {
            return widget::container(text::body("Opening your library…"))
                .center(Fill)
                .into();
        }
        if self.library.feeds.is_empty() && self.library.stats.articles == 0 {
            return dialogs::welcome(size).map(Message::Dialog);
        }
        let compact = self.magazine() || size.width < 715.;
        // The responsive pane excludes the sidebar, unlike the window width.
        self.reading.compact.set(compact);
        let next = self
            .reading
            .article
            .as_ref()
            .and_then(|article| self.library.up_next(&article.stable_id));
        if self.reading.book || compact && self.show_reader && self.reading.article.is_some() {
            return self
                .reading
                .view(compact, size, &self.media.article, next)
                .map(Message::Read);
        }
        if compact {
            return self.stories(size);
        }
        let width = (size.width * 0.36).clamp(290., 405.);
        let article = if self.reading.article.is_some() {
            self.reading
                .view(
                    false,
                    Size::new(size.width - width - 8., size.height),
                    &self.media.article,
                    next,
                )
                .map(Message::Read)
        } else {
            dialogs::reader_welcome().map(Message::Dialog)
        };
        widget::Row::new()
            .spacing(8)
            .push(widget::container(self.stories(Size::new(width, size.height))).width(width))
            .push(article)
            .height(Fill)
            .into()
    }
    fn stories(&self, size: Size) -> Element<'_, Message> {
        let width = size.width;
        let library = &self.library;
        let magazine = self.magazine();
        let mut search = widget::search_input(
            if width < 365. {
                "Search"
            } else {
                "Search all articles"
            },
            library.query.as_str(),
        )
        .id(self.search_id.clone())
        .on_input(Message::Search)
        .on_focus(Message::Focus(true))
        .on_unfocus(Message::Focus(false))
        .on_submit(|_| Message::SubmitSearch);
        if !library.query.is_empty() {
            search = search.on_clear(Message::Search(String::new()));
        }
        let mut controls = widget::Row::new().align_y(Alignment::Center).spacing(3);
        if magazine && width >= 680. {
            controls = controls
                .push(self.magazine_title())
                .push(widget::container(search).width(290));
        } else {
            // Keep the input at the same child index as the heading disappears.
            controls = controls
                .push(widget::space().width(0))
                .push(widget::container(search).width(Fill));
        }
        if library.query.trim().is_empty() {
            if matches!(library.scope, Scope::Feed(_) | Scope::Folder(_)) {
                controls = controls.push(action(
                    "edit-symbolic",
                    "Manage subscription or folder",
                    Message::Dialog(Dialog::Manage(library.scope.clone())),
                ));
            }
            if !library.items.is_empty() && library.scope != Scope::Continue {
                controls = controls.push(if library.scope == Scope::History {
                    action(
                        "edit-clear-all-symbolic",
                        "Clear reading history",
                        Message::Dialog(Dialog::ClearHistory),
                    )
                } else if library.scope == Scope::Starred {
                    action(
                        "non-starred-symbolic",
                        "Remove all stars",
                        Message::Dialog(Dialog::UnstarAll),
                    )
                } else {
                    action(
                        "emblem-ok-symbolic",
                        "Mark all as read",
                        Message::Dialog(Dialog::MarkRead(library.scope.clone())),
                    )
                });
            }
        }
        controls = controls.push(if magazine {
            action(
                "rows-symbolic",
                "Switch to list view  (V)",
                Message::ToggleLayout,
            )
        } else {
            action(
                "magazine-symbolic",
                "Switch to magazine view  (V)",
                Message::ToggleLayout,
            )
        });
        controls = controls.push(action(
            "filters-symbolic",
            "Filter articles or save a smart folder  (Ctrl+Shift+F)",
            Message::Filters,
        ));
        controls = controls.push(
            button::icon(icon::from_name("view-refresh-symbolic"))
                .name("Refresh feeds")
                .tooltip(if self.refreshing {
                    "Refreshing feeds…"
                } else {
                    "Refresh feeds  (R)"
                })
                .on_press_maybe((!self.refreshing).then_some(Message::Refresh(false))),
        );
        let mut list = widget::Column::new()
            .spacing(4)
            .push(widget::container(controls).padding([10, 9]));
        if library.scope == Scope::Morning
            && library.query.trim().is_empty()
            && (!magazine || library.items.is_empty())
        {
            list = list.push(
                widget::container(
                    widget::Column::new()
                        .spacing(3)
                        .push(text::title3("Morning Edition"))
                        .push(text::caption(format!(
                            "{}   ·   Favorite feeds",
                            library.day.strftime("%A, %B %-d")
                        ))),
                )
                .padding([6, 14]),
            );
        }
        let today = matches!(library.scope, Scope::Today | Scope::Morning)
            && library.query.trim().is_empty();
        if let Scope::Filtered(entry) = &library.scope
            && library.query.trim().is_empty()
        {
            use cosmic::iced::advanced::text::{Ellipsize, EllipsizeHeightLimit};
            let title = if entry.id.is_some() {
                entry.name.clone()
            } else {
                "Filtered articles".to_string()
            };
            let f = &entry.filter;
            let mut rules = Vec::new();
            if !f.terms.is_empty() {
                rules.push(format!("“{}”", f.terms));
            }
            if let Some(id) = &f.folder_id {
                rules.push(
                    library
                        .folders
                        .iter()
                        .find(|folder| &folder.stable_id == id)
                        .map_or_else(|| "Folder unavailable".into(), |folder| folder.name.clone()),
                );
            }
            if let Some(id) = &f.feed_id {
                rules.push(
                    library
                        .feeds
                        .iter()
                        .find(|feed| &feed.stable_id == id)
                        .map_or_else(
                            || "Feed unavailable".into(),
                            |feed| feed.display_name.clone(),
                        ),
                );
            }
            if f.days > 0 {
                rules.push(if f.days == 1 {
                    "Today".into()
                } else {
                    format!("Last {} days", f.days)
                });
            }
            if f.unread {
                rules.push("Unread".into());
            }
            if f.starred {
                rules.push("Starred".into());
            }
            if f.later {
                rules.push("Read Later".into());
            }
            let header = widget::Row::new()
                .align_y(Alignment::Center)
                .spacing(6)
                .push(
                    widget::Column::new()
                        .width(Fill)
                        .spacing(4)
                        .push(
                            text::title3(title)
                                .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1))),
                        )
                        .push(
                            text::caption(rules.join(" · "))
                                .class(theme::Text::Accent)
                                .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(2))),
                        ),
                )
                .push(action(
                    "window-close-symbolic",
                    "Clear filter and return to Library",
                    Message::Select(Scope::Library),
                ));
            list = list.push(widget::container(header).padding([6, 16]));
        }
        if today && library.scope != Scope::Morning && !(magazine && width >= 680.) {
            list = list.push(
                widget::container(text::title3(library.day.strftime("%A, %B %-d").to_string()))
                    .padding([4, 16]),
            );
        }
        if library.pending > 0 {
            let count = library.pending;
            let label = if count == 1 {
                "Show 1 new article".to_owned()
            } else {
                format!("Show {count} new articles")
            };
            list = list.push(
                widget::container(button::suggested(label).on_press(Message::Reload))
                    .center_x(Fill),
            );
        }
        if library.items.is_empty() {
            if self.refreshing
                && library.query.trim().is_empty()
                && matches!(
                    library.scope,
                    Scope::Unread
                        | Scope::Library
                        | Scope::Feed(_)
                        | Scope::Folder(_)
                        | Scope::Today
                )
            {
                let update = widget::Column::new()
                    .align_x(Alignment::Center)
                    .spacing(12)
                    .push(widget::indeterminate_circular().size(32.))
                    .push(text::title4("Checking for new articles…"));
                list = list.push(widget::container(update).center(Fill));
            } else if library.loading {
                list = list.push(widget::container(text::body("Loading…")).center(Fill));
            } else {
                list = list.push(
                    dialogs::empty(
                        !library.feeds.is_empty()
                            && library.feeds.iter().all(|f| f.consecutive_failures > 0),
                        &library.scope,
                        !library.query.is_empty(),
                        library.stats.articles > 0,
                    )
                    .map(Message::Dialog),
                );
            }
        } else {
            let mut rows = if magazine && library.scope == Scope::Morning && today {
                self.edition_rows(size)
            } else if magazine {
                self.magazine_rows(size, today)
            } else {
                let mut rows = widget::Column::new().width(Fill).spacing(4).padding([0, 6]);
                for (index, item) in library.items.iter().enumerate() {
                    rows = rows.push(
                        widget::container(self.story(item, width, today && index == 0))
                            .width(Fill)
                            .id(reveal::id(&item.stable_id)),
                    );
                }
                rows
            };
            if library.more.is_some() {
                rows = rows.push(
                    widget::container(
                        button::standard(if library.query.trim().is_empty() {
                            "Load older articles"
                        } else {
                            "More results"
                        })
                        .on_press(Message::More),
                    )
                    .padding(12)
                    .center_x(Fill),
                );
            }
            let mut stories = widget::scrollable(rows)
                .width(Fill)
                .name("Articles")
                .id("stories")
                .height(Fill);
            if magazine {
                stories = stories.on_scroll(|view| Message::GridScrolled(view.absolute_offset().y));
            }
            list = list.push(stories);
        }
        widget::container(list)
            .class(if magazine {
                theme::Container::Background
            } else {
                theme::Container::Primary
            })
            .width(Fill)
            .height(Fill)
            .into()
    }
    fn story<'a>(
        &'a self,
        item: &'a ArticleListItem,
        width: f32,
        lead: bool,
    ) -> Element<'a, Message> {
        let selected = self.library.selected.as_ref() == Some(&item.stable_id);
        let image = item
            .thumbnail_url
            .as_ref()
            .and_then(|url| self.media.thumbnails.get(url));
        // Keep date formatting, title layout and the context menu alive when
        // another article updates or the reader reports a scroll position.
        let today = matches!(self.library.scope, Scope::Today | Scope::Morning)
            && self.library.query.trim().is_empty();
        let queue = self.library.scope == Scope::Later && self.library.query.trim().is_empty();
        let key = (
            &item.stable_id,
            &item.title,
            &item.feed_name,
            &item.article_url,
            (item.published_at, item.updated_at, today, lead, queue),
            item.is_unread,
            (item.is_starred, item.later),
            item.resume,
            selected,
            width >= 300.,
            width >= 350.,
            image.map(|i| i.id()),
        );
        widget::lazy(key, move |_| {
            Self::story_row(item, width, selected, image, today, lead, queue)
        })
        .into()
    }
    fn story_meta(
        item: &ArticleListItem,
        today: bool,
        queue: bool,
    ) -> widget::Row<'static, Message, cosmic::Theme> {
        use cosmic::iced::advanced::text::{Ellipsize, EllipsizeHeightLimit};
        let source = if item.is_unread {
            format!("●  {}", item.feed_name)
        } else {
            item.feed_name.clone()
        };
        let mut meta = widget::Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(
                text::caption_heading(source)
                    .class(theme::Text::Accent)
                    .width(Fill)
                    .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1))),
            );
        if item.is_starred {
            meta = meta.push(crate::symbols::symbol("starred-symbolic").icon().size(14));
        }
        if item.later.is_some() && !queue {
            meta = meta.push(crate::symbols::symbol("saved-symbolic").icon().size(14));
        }
        let timestamp = item.published_at.or(item.updated_at);
        let when = if today {
            timestamp
                .and_then(|s| Timestamp::from_second(s).ok())
                .map(|t| {
                    t.to_zoned_datetime(TimeZone::system())
                        .strftime("%-I:%M %p")
                        .to_string()
                })
                .unwrap_or_default()
        } else {
            date(timestamp)
        };
        meta = meta.push(text::caption(when));
        meta
    }

    fn with_status(
        mut details: widget::Column<'static, Message, cosmic::Theme>,
        item: &ArticleListItem,
        queue: bool,
    ) -> widget::Column<'static, Message, cosmic::Theme> {
        if queue && let Some(cached) = item.later {
            details = details.push(text::caption(if cached {
                "Full text offline"
            } else {
                "Saved from feed"
            }));
        }
        if let Some(point) = item.resume {
            let label = if point.percent == 100 {
                "Finished".into()
            } else if point.full_text {
                format!("Full article · {}%", point.percent)
            } else {
                format!("{}%", point.percent)
            };
            details = details.push(
                widget::Row::new()
                    .align_y(Alignment::Center)
                    .spacing(10)
                    .push(
                        widget::determinate_linear(f32::from(point.percent) / 100.)
                            .girth(3)
                            .width(Fill),
                    )
                    .push(text::caption(label)),
            );
        }
        details
    }

    fn story_row(
        item: &ArticleListItem,
        width: f32,
        selected: bool,
        image: Option<&iced::widget::image::Handle>,
        today: bool,
        lead: bool,
        queue: bool,
    ) -> Element<'static, Message> {
        let meta = Self::story_meta(item, today, queue);
        let details = widget::Column::new()
            .spacing(5)
            .width(Fill)
            .push(meta)
            .push(
                widget::text(reading::headline(&item.title))
                    .size(if lead { 21. } else { 16. })
                    .font(if lead || item.is_unread || selected {
                        font::semibold()
                    } else {
                        font::default()
                    })
                    .line_height(1.30),
            );
        let details = Self::with_status(details, item, queue);
        let mut content = widget::Row::new()
            .width(Fill)
            .align_y(Alignment::Center)
            .spacing(12)
            .push(details);
        if width >= 300.
            && let Some(handle) = image
        {
            let scale = if width < 350. { 0.8 } else { 1. };
            content = content.push(
                widget::image(handle.clone())
                    .width(92. * scale)
                    .height(66. * scale)
                    .content_fit(iced::ContentFit::Contain)
                    .border_radius(8.),
            );
        }
        let story = button::custom(content)
            .name(item.title.clone())
            .description(accessible_story(item))
            .width(Fill)
            .padding([13, 14])
            .class(theme::Button::ListItem([10.; 4]))
            .selected(selected)
            .on_press(Message::Open(item.stable_id.clone()));
        widget::context_menu(story, Some(story_menu(item)))
            .on_surface_action(Message::Surface)
            .into()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Tab(bool),
    Escape,
    Quit,
    Search,
    Find,
    FindStep(bool),
    FindEnter(bool),
    Filters,
    Add,
    Discover,
    Import,
    Settings,
    Refresh,
    Unread,
    Library,
    Starred,
    Continue,
    Today,
    Later,
    SaveLater,
    Layout,
    Move(bool),
    Open,
    Star,
    Read,
    Copy,
    Original,
    FullText,
    Morning,
    History,
    Help,
    SaveImage,
    Contents,
    PagePreview,
    UndoJump,
    PreviewEdge(bool),
    PreviewDigit(Option<u8>),
    FocusMode,
    Book,
    Zoom(i16),
    Previous,
    Next,
    Up,
    Down,
}
// COSMIC can send a new fractional scale without a matching fullscreen
// configure. Compare logical dimensions after the window event has settled.
// A new fullscreen request leaves the active article and its anchor intact.
pub fn check_fullscreen(id: window::Id, scale: f32) -> Job {
    window::monitor_size(id).then(move |monitor| {
        window::size(id).then(move |size| {
            if !stale_fullscreen_size(size, monitor) {
                return Task::none();
            }
            window::mode(id).then(move |mode| {
                if mode == window::Mode::Fullscreen {
                    Task::done(Action::App(Message::RefreshFullscreen(id, scale)))
                } else {
                    Task::none()
                }
            })
        })
    })
}

fn stale_fullscreen_size(size: Size, monitor: Option<Size>) -> bool {
    let Some(output) = monitor else {
        return false;
    };
    // Display modes may be reported before rotation. Allow a logical
    // pixel of rounding when converting a fractional scale in either direction.
    let matches = |width: f32, height: f32| {
        (size.width - width).abs() <= 1. && (size.height - height).abs() <= 1.
    };
    size.width > 0.
        && size.height > 0.
        && output.width > 0.
        && output.height > 0.
        && !matches(output.width, output.height)
        && !matches(output.height, output.width)
}

pub fn key_event(
    event: iced::Event,
    status: iced::event::Status,
    id: window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Window(window::Event::Rescaled(scale)) => {
            return Some(Message::DisplayScale(id, scale));
        }
        iced::Event::Window(window::Event::Resized(_)) => return Some(Message::Resized(id)),
        _ => {}
    }
    let iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        repeat,
        ..
    }) = event
    else {
        return None;
    };
    // X11 keymaps can give F1 a different unmodified symbol. Respect
    // keyboard remapping when a printable key is assigned to this position.
    if !repeat
        && modifiers.is_empty()
        && physical_key == keyboard::key::Physical::Code(keyboard::key::Code::F1)
        && !matches!(key, Key::Character(_))
    {
        return Some(Message::Shortcut(Shortcut::Help));
    }
    if status == iced::event::Status::Captured {
        // COSMIC captures Enter in text fields, but on_submit doesn't pass
        // modifiers through. Only the focused article field handles this.
        if key == Key::Named(Named::Enter) && !repeat {
            return Some(Message::Shortcut(Shortcut::FindEnter(!modifiers.shift())));
        }
        // Function keys never type text. Keep help available even when
        // a focused toolkit control consumed F1, but leave typed ? alone.
        if key != Key::Named(Named::F1)
            && !matches!(
                binding(key.as_ref(), modifiers),
                Some(Shortcut::Escape | Shortcut::Find | Shortcut::FindStep(_))
            )
        {
            return None;
        }
    }
    let shortcut = binding(key.as_ref(), modifiers)?;
    if repeat
        && !matches!(
            shortcut,
            Shortcut::Move(_)
                | Shortcut::Zoom(_)
                | Shortcut::Up
                | Shortcut::Down
                | Shortcut::Previous
                | Shortcut::Next
        )
    {
        return None;
    }
    Some(Message::Shortcut(shortcut))
}

fn binding(key: Key<&str>, mods: Modifiers) -> Option<Shortcut> {
    use Shortcut::*;
    if mods.alt() || mods.logo() {
        return None;
    }
    if matches!(key, Key::Named(Named::F1))
        || !mods.control()
            && (key == Key::Character("?") || mods.shift() && key == Key::Character("/"))
    {
        return Some(Help);
    }
    Some(if mods.control() {
        match key {
            Key::Character("q") => Quit,
            Key::Character("z") if !mods.shift() => UndoJump,
            Key::Character("s") => SaveImage,
            Key::Character("r") => Refresh,
            Key::Character("f" | "F") if mods.shift() => Filters,
            Key::Character("f") => Find,
            Key::Character("g" | "G") => FindStep(!mods.shift()),
            Key::Character("n") => Add,
            Key::Character("d") => Discover,
            Key::Character("o") => Import,
            Key::Character(",") => Settings,
            Key::Character("1") => Unread,
            Key::Character("2") => Library,
            Key::Character("3") => Starred,
            Key::Character("4") => Continue,
            Key::Character("5") => Today,
            Key::Character("6") => Later,
            Key::Character("7") => Morning,
            Key::Character("8") => History,
            Key::Character("c") if mods.shift() => Copy,
            Key::Character("=" | "+") => Zoom(5),
            Key::Character("-") => Zoom(-5),
            Key::Character("0") => Zoom(0),
            _ => return None,
        }
    } else {
        match key {
            Key::Named(Named::Tab) => Tab(mods.shift()),
            Key::Named(Named::Escape) => Escape,
            Key::Named(Named::F3) => FindStep(!mods.shift()),
            Key::Named(Named::F10) => FocusMode,
            Key::Named(Named::F11) => Book,
            Key::Named(Named::Enter) => Open,
            Key::Character(" ") if mods.shift() => Previous,
            Key::Named(Named::ArrowRight | Named::PageDown) | Key::Character(" ") => Next,
            Key::Named(Named::ArrowLeft | Named::PageUp) => Previous,
            Key::Named(Named::ArrowDown) => Down,
            Key::Named(Named::ArrowUp) => Up,
            Key::Character("j") => Move(true),
            Key::Character("k") => Move(false),
            Key::Character("m") => Read,
            Key::Character("s") => Star,
            Key::Character("l") => SaveLater,
            Key::Character("v") => Layout,
            Key::Character("f") => FullText,
            Key::Character("c") => Contents,
            Key::Character("g") => PagePreview,
            Key::Character(s) if matches!(s.as_bytes(), [b'0'..=b'9']) => {
                PreviewDigit(Some(s.as_bytes()[0] - b'0'))
            }
            Key::Named(Named::Backspace) => PreviewDigit(None),
            Key::Named(Named::Home) => PreviewEdge(false),
            Key::Named(Named::End) => PreviewEdge(true),
            Key::Character("o") => Original,
            Key::Character("r") => Refresh,
            Key::Character("/") => Search,
            _ => return None,
        }
    })
}

// Back keeps the article cached for a quick return. List actions still
// target the selected row, but only a visible reader gets reader shortcuts.
fn targets_hidden_reader(message: &Message, compact: bool, reader_focused: bool) -> bool {
    compact && !reader_focused && matches!(message, Message::Read(_))
}

impl FeedLizard {
    pub fn focus_search(&mut self) -> Job {
        if self.library.feeds.is_empty() && self.library.stats.articles == 0 {
            return Task::none();
        }
        if self.core.is_condensed() {
            self.core.nav_bar_set_toggled(false);
        }
        self.library.cancel_open();
        self.reading.leave_reader();
        self.show_reader = false;
        self.search_focused = true;
        widget::text_input::focus(self.search_id.clone())
    }

    pub fn shortcut(&mut self, key: Shortcut) -> Job {
        use Shortcut as S;
        if self.reading.viewing_image() && !self.dialogs.is_open() {
            if let S::Tab(back) = key
                && let Some(id) = self.reading.photo_control(Some(back))
            {
                return widget::text_input::focus(id);
            }
            return match key {
                S::Escape => self.read(Read::Back),
                S::SaveImage => self.update(Message::Read(Read::SaveImage)),
                S::Zoom(delta) => self.read(Read::Zoom(delta)),
                S::Previous => self.read(Read::Previous),
                S::Next => self.read(Read::Next),
                S::Up => self.read(Read::Up),
                S::Down => self.read(Read::Down),
                S::Quit => self.update(Message::Quit),
                _ => Task::none(),
            };
        }
        if let S::Tab(back) = key {
            let focus = if back {
                iced::widget::operation::focus_previous()
            } else {
                iced::widget::operation::focus_next()
            };
            return if self.dialogs.is_open() || self.reading.selected_section().is_some() {
                focus.chain(reveal::dialog_focus())
            } else {
                focus
            };
        }
        if self.dialogs.showing_shortcuts() {
            let delta = match key {
                S::Up => -58.,
                S::Down => 58.,
                S::Next => 200.,
                S::Previous => -200.,
                S::Escape | S::Help => return self.update(Message::Dialog(Dialog::Close)),
                _ => return Task::none(),
            };
            return scrollable::scroll_by(
                "dialog-scroll".into(),
                scrollable::AbsoluteOffset { x: 0., y: delta },
            );
        }
        if self.dialogs.is_open() {
            return if key == S::Escape {
                self.update(Message::Dialog(self.dialogs.escape()))
            } else {
                Task::none()
            };
        }
        let navigation_only =
            self.core.is_condensed() && self.core.nav_bar_active() && self.nav_model().is_some();
        let reader_focused = self.reading.book || self.show_reader;
        if let S::FindEnter(forward) = key {
            return if self.reading.find_focused() && !navigation_only && !self.search_focused {
                self.read(Read::FindStep(forward))
            } else {
                Task::none()
            };
        }
        if self.reading.finding() && !navigation_only && !self.search_focused {
            match key {
                S::Escape => return self.read(Read::Back),
                S::Find => return self.read(Read::Find),
                S::FindStep(forward) => return self.read(Read::FindStep(forward)),
                S::Up | S::Down if self.reading.find_focused() => {
                    return self.read(Read::FindStep(key == S::Down));
                }
                S::Quit => return self.update(Message::Quit),
                // Keystrokes can arrive before the new field receives focus
                // or after a click in the article. Don't invoke story actions.
                _ => return Task::none(),
            }
        }
        if reader_focused
            && !self.search_focused
            && let Some(i) = self.reading.selected_section()
        {
            match key {
                S::Open => return self.read(Read::Jump(i)),
                S::Up | S::Previous => return self.read(Read::Up),
                S::Down | S::Next => return self.read(Read::Down),
                S::Escape | S::Contents => return self.read(Read::Back),
                S::Quit => return self.update(Message::Quit),
                _ => return Task::none(),
            }
        }
        if reader_focused && !self.search_focused && !navigation_only && self.reading.previewing() {
            match key {
                S::Open => return self.read(Read::AcceptPage),
                S::Escape | S::PagePreview => return self.read(Read::Back),
                S::PreviewEdge(last) => return self.read(Read::PreviewEdge(last)),
                S::PreviewDigit(digit) => return self.read(Read::PreviewDigit(digit)),
                S::Up | S::Previous => return self.read(Read::Previous),
                S::Down | S::Next => return self.read(Read::Next),
                S::Zoom(_) | S::Book | S::Find | S::Quit | S::Help => (),
                _ => return Task::none(),
            }
        }
        if matches!(key, S::FocusMode) && reader_focused && !self.search_focused {
            if self.reading.book {
                return self.read(Read::FocusMode);
            }
            self.reading.focus_mode = true;
            self.reading.focus_activity();
            return self.read(Read::Book);
        }
        if key == S::Escape {
            self.library.cancel_open();
            if navigation_only {
                self.core.nav_bar_set_toggled(false);
                return Task::none();
            }
            if self.reading.book || self.show_reader && !self.search_focused {
                return self.read(Read::Back);
            }
            if self.search_focused || !self.library.query.is_empty() {
                self.search_focused = false;
                return Task::batch([
                    self.search(String::new()),
                    widget::text_input::focus(widget::Id::new("unfocus-reader")),
                ]);
            }
            return Task::none();
        }
        if self.search_focused && !navigation_only && key != S::Quit {
            return Task::none();
        }
        if navigation_only
            && matches!(
                key,
                S::Unread
                    | S::Library
                    | S::Starred
                    | S::Continue
                    | S::Today
                    | S::Later
                    | S::History
                    | S::Morning
            )
        {
            self.core.nav_bar_set_toggled(false);
        }
        if self.reading.book
            && matches!(
                key,
                S::Add
                    | S::Search
                    | S::Filters
                    | S::Discover
                    | S::Import
                    | S::Open
                    | S::Unread
                    | S::Library
                    | S::Starred
                    | S::Continue
                    | S::Today
                    | S::Morning
                    | S::History
                    | S::Later
            )
        {
            return Task::none();
        }
        let message = match key {
            S::Tab(_) | S::Escape => return Task::none(),
            S::Find | S::FindStep(_)
                if reader_focused && !navigation_only && self.reading.article.is_some() =>
            {
                return self.read(Read::Find);
            }
            S::Find => return self.focus_search(),
            S::FindStep(_) | S::FindEnter(_) => return Task::none(),
            S::Search => return self.focus_search(),
            S::Quit => Message::Quit,
            S::Refresh => Message::Refresh(false),
            S::Settings => Message::Dialog(self.settings()),
            S::Add => Message::Dialog(Dialog::Add),
            S::Discover => Message::Dialog(Dialog::Discover),
            S::Import => Message::Dialog(Dialog::Import),
            S::Filters if !(self.library.feeds.is_empty() && self.library.stats.articles == 0) => {
                Message::Filters
            }
            S::Filters => return Task::none(),
            S::Unread => Message::Select(Scope::Unread),
            S::Library => Message::Select(Scope::Library),
            S::Starred => Message::Select(Scope::Starred),
            S::Continue => Message::Select(Scope::Continue),
            S::Today => Message::Select(Scope::Today),
            S::Later => Message::Select(Scope::Later),
            S::Morning => Message::Select(Scope::Morning),
            S::History => Message::Select(Scope::History),
            S::Help => Message::Dialog(Dialog::Shortcuts),
            S::SaveImage => return Task::none(),
            _ if navigation_only
                || (self.library.feeds.is_empty() && self.library.stats.articles == 0) =>
            {
                return Task::none();
            }
            S::Layout if !self.reading.book => Message::ToggleLayout,
            S::Layout => return Task::none(),
            S::Move(next) if reader_focused => return self.follow_story(next),
            S::Move(next) => return self.move_selection(next, 1),
            S::Previous | S::Next if self.magazine() && !reader_focused => {
                return self.move_selection(key == S::Next, 1);
            }
            S::Open => return self.open_selected(),
            S::Star | S::Read | S::SaveLater => {
                if !reader_focused && let Some(index) = self.library.selected_index() {
                    let item = &self.library.items[index];
                    if key == S::SaveLater {
                        Message::SetLater(item.stable_id.clone(), item.later.is_none())
                    } else if key == S::Star {
                        Message::ToggleStar(item.stable_id.clone())
                    } else {
                        Message::ToggleRead(item.stable_id.clone())
                    }
                } else {
                    Message::Read(if key == S::SaveLater {
                        Read::Later
                    } else if key == S::Star {
                        Read::Star
                    } else {
                        Read::Read
                    })
                }
            }
            S::Up | S::Down if !reader_focused => {
                return self.move_selection(
                    key == S::Down,
                    if self.magazine() {
                        let (columns, lead) = self.library.grid_layout.get();
                        if lead && key == S::Down && self.library.selected_index() == Some(0) {
                            1
                        } else {
                            columns
                        }
                    } else {
                        1
                    },
                );
            }
            S::Original => Message::Read(Read::Original),
            S::Copy => Message::Read(Read::Copy),
            S::FullText => Message::Read(Read::FullText),
            S::UndoJump => {
                if reader_focused && let Some(id) = self.reading.jump_undo_id() {
                    return self.read(Read::UndoJump(id));
                }
                return Task::none();
            }
            S::PagePreview
                if reader_focused && !navigation_only && self.reading.can_preview_pages() =>
            {
                Message::Read(Read::PagePreview)
            }
            S::PreviewDigit(_) | S::PreviewEdge(_) | S::PagePreview => return Task::none(),
            S::Contents => Message::Read(Read::Contents),
            S::FocusMode => return Task::none(),
            S::Book => Message::Read(Read::Book),
            S::Zoom(delta) => Message::Read(Read::Zoom(delta)),
            S::Previous => Message::Read(Read::Previous),
            S::Next => Message::Read(Read::Next),
            S::Up => Message::Read(Read::Up),
            S::Down => Message::Read(Read::Down),
        };
        if targets_hidden_reader(&message, self.reading.compact.get(), reader_focused) {
            return Task::none();
        }
        self.update(message)
    }
    fn move_selection(&mut self, next: bool, step: usize) -> Job {
        if self.library.loading {
            return Task::none();
        }
        let Some(index) = self.library.next_index(next, step) else {
            return Task::none();
        };
        let id = self.library.items[index].stable_id.clone();
        if self.show_reader {
            self.open(id);
        } else {
            self.library.highlight(id);
        }
        reveal::selection(&self.library.items[index].stable_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fullscreen_detects_stale_geometry_in_both_scale_directions() {
        let normal = Size::new(1280., 800.);
        let scaled = Size::new(1024., 640.);
        assert!(stale_fullscreen_size(normal, Some(scaled)));
        assert!(stale_fullscreen_size(scaled, Some(normal)));
        assert!(!stale_fullscreen_size(scaled, Some(scaled)));
        assert!(!stale_fullscreen_size(normal, None));
        assert!(!stale_fullscreen_size(normal, Some(Size::ZERO)));
        assert!(!stale_fullscreen_size(Size::ZERO, Some(normal)));
        let fractional = Size::new(1280. / 1.5, 800. / 1.5);
        assert!(!stale_fullscreen_size(
            Size::new(853., 533.),
            Some(fractional)
        ));
        assert!(!stale_fullscreen_size(
            Size::new(533., 853.),
            Some(fractional)
        ));
    }

    #[test]
    fn scale_changes_reach_the_reader_even_when_a_widget_captures_input() {
        let id = window::Id::unique();
        let event = iced::Event::Window(window::Event::Rescaled(1.25));
        assert!(matches!(
            key_event(event, iced::event::Status::Captured, id),
            Some(Message::DisplayScale(window, 1.25)) if window == id
        ));
    }

    #[test]
    fn image_save_shortcut_is_separate_from_starring() {
        assert!(matches!(
            binding(Key::Character("s"), Modifiers::CTRL),
            Some(Shortcut::SaveImage)
        ));
        assert!(matches!(
            binding(Key::Character("s"), Modifiers::empty()),
            Some(Shortcut::Star)
        ));
        assert!(matches!(
            binding(Key::Character("?"), Modifiers::SHIFT),
            Some(Shortcut::Help)
        ));
    }

    #[test]
    fn compact_list_never_sends_shortcuts_to_a_cached_article() {
        for command in [
            Read::Next,
            Read::Previous,
            Read::FullText,
            Read::Book,
            Read::Zoom(5),
            Read::Original,
            Read::Copy,
            Read::Read,
            Read::Star,
        ] {
            let message = Message::Read(command);
            assert!(targets_hidden_reader(&message, true, false));
            assert!(!targets_hidden_reader(&message, false, false));
            assert!(!targets_hidden_reader(&message, true, true));
        }
        for message in [
            Message::SetStar("selected".into(), true),
            Message::SetRead("selected".into(), true),
            Message::Refresh(false),
        ] {
            assert!(!targets_hidden_reader(&message, true, false));
        }
    }

    #[test]
    fn preview_shortcuts_preserve_find_next_and_previous() {
        assert_eq!(
            binding(Key::Character("2"), Modifiers::empty()),
            Some(Shortcut::PreviewDigit(Some(2)))
        );
        assert_eq!(
            binding(Key::Named(Named::Backspace), Modifiers::empty()),
            Some(Shortcut::PreviewDigit(None))
        );
        assert_eq!(
            binding(Key::Character("2"), Modifiers::CTRL),
            Some(Shortcut::Library)
        );
        assert_eq!(binding(Key::Character("٢"), Modifiers::empty()), None);
        assert_eq!(
            binding(Key::Character("z"), Modifiers::CTRL),
            Some(Shortcut::UndoJump)
        );
        assert_eq!(binding(Key::Character("z"), Modifiers::empty()), None);
        assert_eq!(
            binding(Key::Character("z"), Modifiers::CTRL | Modifiers::SHIFT),
            None
        );
        assert_eq!(
            binding(Key::Character("g"), Modifiers::empty()),
            Some(Shortcut::PagePreview)
        );
        for (key, last) in [(Named::Home, false), (Named::End, true)] {
            assert_eq!(
                binding(Key::Named(key), Modifiers::empty()),
                Some(Shortcut::PreviewEdge(last))
            );
        }
        assert_eq!(
            binding(Key::Character("g"), Modifiers::CTRL),
            Some(Shortcut::FindStep(true))
        );
        assert_eq!(
            binding(Key::Character("G"), Modifiers::CTRL | Modifiers::SHIFT),
            Some(Shortcut::FindStep(false))
        );
    }

    #[test]
    fn list_navigation_keys_are_distinct_from_reader_keys() {
        for (key, expected) in [
            (Named::ArrowUp, Shortcut::Up),
            (Named::ArrowDown, Shortcut::Down),
            (Named::Enter, Shortcut::Open),
            (Named::PageUp, Shortcut::Previous),
            (Named::PageDown, Shortcut::Next),
        ] {
            assert_eq!(binding(Key::Named(key), Modifiers::empty()), Some(expected));
        }
        assert_eq!(
            binding(Key::Character("j"), Modifiers::empty()),
            Some(Shortcut::Move(true))
        );
        assert_eq!(
            binding(Key::Character("k"), Modifiers::empty()),
            Some(Shortcut::Move(false))
        );
    }

    #[test]
    fn keyboard_distinguishes_text_controls_and_reader_commands() {
        assert_eq!(
            binding(Key::Named(Named::F11), Modifiers::empty()),
            Some(Shortcut::Book)
        );
        assert_eq!(
            binding(Key::Character("f"), Modifiers::CTRL),
            Some(Shortcut::Find)
        );
        assert_eq!(
            binding(Key::Character("/"), Modifiers::empty()),
            Some(Shortcut::Search)
        );
        assert_eq!(
            binding(Key::Named(Named::F3), Modifiers::SHIFT),
            Some(Shortcut::FindStep(false))
        );
        assert_eq!(
            binding(Key::Character("g"), Modifiers::CTRL),
            Some(Shortcut::FindStep(true))
        );
        assert_eq!(
            binding(Key::Character("f"), Modifiers::empty()),
            Some(Shortcut::FullText)
        );
        assert_eq!(
            binding(Key::Character("v"), Modifiers::empty()),
            Some(Shortcut::Layout)
        );
        assert_eq!(binding(Key::Character("v"), Modifiers::CTRL), None);
        assert_eq!(binding(Key::Character("c"), Modifiers::CTRL), None);
        assert_eq!(
            binding(Key::Character("c"), Modifiers::CTRL | Modifiers::SHIFT),
            Some(Shortcut::Copy)
        );
        assert_eq!(
            binding(Key::Named(Named::Tab), Modifiers::SHIFT),
            Some(Shortcut::Tab(true))
        );
        assert_eq!(binding(Key::Character("j"), Modifiers::ALT), None);
    }
}
