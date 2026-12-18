// SPDX-License-Identifier: MPL-2.0
mod magazine;
use super::*;
use cosmic::iced::{
    Alignment,
    Length::Fill,
    keyboard::{self, Key, Modifiers, key::Named},
};
use cosmic::widget::{button, icon, menu, text};
use cosmic::{font, theme};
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
        if !self.library.feeds.is_empty() {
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
                    } else if scope != &Scope::Continue {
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
        if self.library.feeds.is_empty() {
            return dialogs::welcome(size).map(Message::Dialog);
        }
        let compact = self.prefs.magazine || size.width < 715.;
        // The responsive pane excludes the sidebar, unlike the window width.
        self.reading.compact.set(compact);
        if self.reading.book || compact && self.show_reader && self.reading.article.is_some() {
            return self
                .reading
                .view(compact, size, &self.media.article)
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
        let magazine = self.prefs.magazine;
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
                controls = controls.push(if library.scope == Scope::Starred {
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
        let today = library.scope == Scope::Today && library.query.trim().is_empty();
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
        if today && !(magazine && width >= 680.) {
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
                        &library.scope,
                        !library.query.is_empty(),
                        library.stats.articles > 0,
                    )
                    .map(Message::Dialog),
                );
            }
        } else {
            let mut rows = if magazine {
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
                        button::standard("Load older articles").on_press(Message::More),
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
        let today = self.library.scope == Scope::Today && self.library.query.trim().is_empty();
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
                widget::text(item.title.clone())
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
    Book,
    Zoom(i16),
    Previous,
    Next,
    Up,
    Down,
}
pub fn key_event(
    event: iced::Event,
    status: iced::event::Status,
    id: window::Id,
) -> Option<Message> {
    if matches!(event, iced::Event::Window(window::Event::Resized(_))) {
        return Some(Message::Resized(id));
    }
    let iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        modifiers,
        repeat,
        ..
    }) = event
    else {
        return None;
    };
    if status == iced::event::Status::Captured && key != Key::Named(Named::Escape) {
        return None;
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
    Some(if mods.control() {
        match key {
            Key::Character("q") => Quit,
            Key::Character("r") => Refresh,
            Key::Character("f" | "F") if mods.shift() => Filters,
            Key::Character("f") => Search,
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
        if self.library.feeds.is_empty() {
            return Task::none();
        }
        if self.core.is_condensed() {
            self.core.nav_bar_set_toggled(false);
        }
        self.library.cancel_open();
        self.show_reader = false;
        self.search_focused = true;
        widget::text_input::focus(self.search_id.clone())
    }

    pub fn shortcut(&mut self, key: Shortcut) -> Job {
        use Shortcut as S;
        if let S::Tab(back) = key {
            let focus = if back {
                iced::widget::operation::focus_previous()
            } else {
                iced::widget::operation::focus_next()
            };
            return if self.dialogs.is_open() {
                focus.chain(reveal::dialog_focus())
            } else {
                focus
            };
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
                S::Unread | S::Library | S::Starred | S::Continue | S::Today | S::Later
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
                    | S::Move(_)
                    | S::Open
                    | S::Unread
                    | S::Library
                    | S::Starred
                    | S::Continue
                    | S::Today
                    | S::Later
            )
        {
            return Task::none();
        }
        let message = match key {
            S::Tab(_) | S::Escape => return Task::none(),
            S::Search => return self.focus_search(),
            S::Quit => Message::Quit,
            S::Refresh => Message::Refresh(false),
            S::Settings => Message::Dialog(self.settings()),
            S::Add => Message::Dialog(Dialog::Add),
            S::Discover => Message::Dialog(Dialog::Discover),
            S::Import => Message::Dialog(Dialog::Import),
            S::Filters if !self.library.feeds.is_empty() => Message::Filters,
            S::Filters => return Task::none(),
            S::Unread => Message::Select(Scope::Unread),
            S::Library => Message::Select(Scope::Library),
            S::Starred => Message::Select(Scope::Starred),
            S::Continue => Message::Select(Scope::Continue),
            S::Today => Message::Select(Scope::Today),
            S::Later => Message::Select(Scope::Later),
            _ if navigation_only || self.library.feeds.is_empty() => return Task::none(),
            S::Layout if !self.reading.book => Message::ToggleLayout,
            S::Layout => return Task::none(),
            S::Move(next) => return self.move_selection(next, 1),
            S::Previous | S::Next if self.prefs.magazine && !reader_focused => {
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
                    if self.prefs.magazine {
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
            Some(Shortcut::Search)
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
