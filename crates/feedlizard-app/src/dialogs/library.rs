use super::*;
use cosmic::iced::advanced::text::Wrapping;

pub(super) struct Directory {
    query: String,
    chosen: [bool; ENTRIES.len()],
    subscribed: [bool; ENTRIES.len()],
}

impl Directory {
    fn new(feeds: &[FeedRecord]) -> Self {
        let ids = discover_feeds::subscribed_ids(feeds);
        Self {
            query: String::new(),
            chosen: [false; ENTRIES.len()],
            subscribed: ENTRIES.map(|entry| discover_feeds::is_subscribed(&entry, &ids)),
        }
    }

    fn view(&self) -> Element<'_, Msg> {
        let filter = self.query.trim().to_lowercase();
        let mut list = w::Column::new().spacing(10).width(Fill);
        let mut found = false;
        for category in discover_feeds::CATEGORIES {
            let mut heading = false;
            for (index, item) in ENTRIES.iter().enumerate() {
                if item.category != category
                    || ![item.name, category, item.website_url]
                        .iter()
                        .any(|field| field.to_lowercase().contains(&filter))
                {
                    continue;
                }
                if !heading {
                    if found {
                        list = list.push(w::divider::horizontal::light());
                    }
                    list = list.push(text::heading(category));
                    heading = true;
                    found = true;
                }
                let row = if self.subscribed[index] {
                    w::checkbox(true).label(format!("{}  ·  Following", item.name))
                } else {
                    w::checkbox(self.chosen[index])
                        .label(item.name)
                        .on_toggle(move |_| Msg::PickFeed(index))
                };
                list = list.push(row.width(Fill));
            }
        }
        if !found {
            list = list.push(text::body("No matching sites. Try another name or topic."));
        }
        let count = self.chosen.iter().filter(|value| **value).count();
        let label = match count {
            0 => "Add Feeds".into(),
            1 => "Add 1 Feed".into(),
            _ => format!("Add {count} Feeds"),
        };
        w::dialog()
            .title("Discover Feeds")
            .width(508.0)
            .max_height(586.0)
            .control(
                w::search_input("Search sites and topics", self.query.as_str())
                    .id(field_id())
                    .on_input(Msg::Input)
                    .on_clear(Msg::Input(String::new())),
            )
            .control(
                w::scrollable(list.padding([6, 10]))
                    .name("Available feeds")
                    .height(Fill),
            )
            .secondary_action(button::standard("Cancel").on_press(Msg::Close))
            .primary_action(submit(label, count > 0))
            .into()
    }
}

pub(super) struct EditFeed {
    id: String,
    publisher: String,
    name: String,
    folders: Vec<(Option<i64>, String)>,
    selected: usize,
    failures: u32,
}

impl EditFeed {
    fn new(feed: &FeedRecord, folders: &[FolderRecord]) -> Self {
        let mut choices = vec![(None, "Unfiled".to_string())];
        choices.extend(folders.iter().map(|folder| {
            let parent = folder
                .parent_id
                .and_then(|id| folders.iter().find(|f| f.id == id));
            let label = parent.map_or_else(
                || folder.name.clone(),
                |p| format!("{} / {}", p.name, folder.name),
            );
            (Some(folder.id), label)
        }));
        let selected = choices
            .iter()
            .position(|item| item.0 == feed.folder_id)
            .unwrap_or_default();
        Self {
            id: feed.stable_id.clone(),
            publisher: feed.publisher_name.clone(),
            name: feed.custom_name.clone().unwrap_or_default(),
            folders: choices,
            selected,
            failures: feed.consecutive_failures,
        }
    }

    fn view(&self) -> Element<'_, Msg> {
        let choices = self
            .folders
            .iter()
            .map(|(_, name)| name.clone())
            .collect::<Vec<_>>();
        let mut fields = w::Column::new()
            .spacing(10)
            .push(text::heading("Display name"))
            .push(field(&self.publisher, &self.name))
            .push(text::caption("Leave blank to use the publisher’s title."))
            .push(text::heading("Folder"))
            .push(w::dropdown(choices, Some(self.selected), Msg::ChooseFolder))
            .push(w::divider::horizontal::light());
        if self.failures > 0 {
            fields = fields.push(text::body(
                "The latest refresh failed. Your saved articles are still available.",
            ));
        }
        fields = fields
            .push(button::standard("Refresh Feed").on_press(Msg::RefreshFeed))
            .push(button::text("Unsubscribe…").on_press(Msg::Unsubscribe(self.id.clone())));
        sheet(
            "Manage Feed",
            fields,
            if self.failures > 0 { 488.0 } else { 430.0 },
        )
        .primary_action(submit("Save", self.name.trim().len() <= 1000))
        .into()
    }
}

fn field<'a>(placeholder: &'a str, value: &'a str) -> Element<'a, Msg> {
    w::text_input(placeholder, value)
        .id(field_id())
        .on_input(Msg::Input)
        .on_submit(|_| Msg::Submit)
        .into()
}

fn web_url(input: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty() || input.chars().any(char::is_control) {
        return None;
    }
    let mut url = if input.contains("://") {
        url::Url::parse(input).ok()?
    } else {
        url::Url::parse(&format!("https://{input}")).ok()?
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

fn add(url: &str, importing: bool) -> Element<'_, Msg> {
    let (title, description, label) = if importing {
        (
            "Feed Address",
            "This file has no subscription URL. Enter the address FeedLizard should use for updates.",
            "Import",
        )
    } else {
        (
            "Add a Feed",
            "Paste a feed URL or enter a website to find its feeds.",
            "Add Feed",
        )
    };
    let valid = web_url(url).is_some();
    let mut content = w::Column::new()
        .spacing(12)
        .push(text::body(description))
        .push(field("https://example.com/feed", url));
    if !valid && !url.trim().is_empty() {
        content = content.push(text::caption(
            "Enter an HTTP or HTTPS address without a username or password.",
        ));
    }
    if !importing {
        content = content.push(
            button::text("Discover Feeds")
                .leading_icon(w::icon::from_name("system-search-symbolic"))
                .on_press(Msg::Discover),
        );
    }
    sheet(
        title,
        content,
        if valid || url.trim().is_empty() {
            284.0
        } else {
            318.0
        },
    )
    .primary_action(submit(label, valid))
    .into()
}

fn candidates(items: &[(String, Option<String>)], selected: usize) -> Element<'_, Msg> {
    let mut list = w::Column::new().spacing(6);
    for (index, (url, title)) in items.iter().enumerate() {
        let icon = if index == selected {
            "object-select-symbolic"
        } else {
            "application-rss+xml-symbolic"
        };
        let title = title.as_deref().filter(|s| !s.is_empty()).unwrap_or("Feed");
        let row = w::Row::new()
            .spacing(12)
            .align_y(Alignment::Center)
            .push(w::icon::from_name(icon).size(18))
            .push(
                w::Column::new()
                    .spacing(3)
                    .width(Fill)
                    .push(text::heading(title).wrapping(Wrapping::WordOrGlyph))
                    .push(text::caption(url.as_str()).wrapping(Wrapping::WordOrGlyph)),
            );
        list = list.push(
            button::custom(row)
                .padding(12)
                .width(Fill)
                .name(title)
                .description(url.as_str())
                .selected(index == selected)
                .class(if index == selected {
                    cosmic::theme::Button::Standard
                } else {
                    cosmic::theme::Button::Text
                })
                .on_press(Msg::ChooseCandidate(index)),
        );
    }
    if items.is_empty() {
        list = list.push(text::body(
            "No feeds found on this site. Try the direct address of a feed.",
        ));
    }
    sheet(
        "Choose a Feed",
        list,
        (155.0 + items.len() as f32 * 84.0).clamp(235.0, 520.0),
    )
    .primary_action(submit("Add Feed", items.get(selected).is_some()))
    .into()
}

pub(super) fn view(screen: &Screen) -> Element<'_, Msg> {
    match screen {
        Screen::Add { url, document } => add(url, document.is_some()),
        Screen::Discover(directory) => directory.view(),
        Screen::Candidates { items, selected } => candidates(items, *selected),
        Screen::Feed(feed) => feed.view(),
        Screen::Folder { id, name } => {
            let mut content = w::Column::new()
                .spacing(12)
                .push(field("Folder name", name));
            if id.is_some() {
                content = content.push(button::text("Delete Folder…").on_press(Msg::DeleteFolder));
            }
            let (title, label, height) = if id.is_some() {
                ("Manage Folder", "Save", 246.0)
            } else {
                ("New Folder", "Create", 198.0)
            };
            sheet(title, content, height)
                .primary_action(submit(label, (1..=1000).contains(&name.trim().len())))
                .into()
        }
        Screen::Confirm {
            title,
            detail,
            label,
            command,
        } => {
            let dialog = w::dialog()
                .title(*title)
                .body(detail.as_str())
                .width(450.0)
                .secondary_action(button::standard("Cancel").on_press(Msg::Close));
            if matches!(command, Storage::MarkAllRead(_)) {
                dialog.primary_action(submit(*label, true)).into()
            } else {
                dialog
                    .primary_action(button::destructive(*label).on_press(Msg::Submit))
                    .into()
            }
        }
        Screen::Settings(_) | Screen::Backup(_) => unreachable!("handled by parent"),
    }
}

impl Dialogs {
    pub(super) fn library_update(
        &mut self,
        msg: Msg,
        feeds: &[FeedRecord],
        folders: &[FolderRecord],
    ) -> Vec<Effect> {
        let feed = |id: &str| feeds.iter().find(|item| item.stable_id == id);
        let folder = |id: i64| folders.iter().find(|item| item.id == id);
        match msg {
            Msg::Add => {
                // A desktop activation can arrive while a key or edit is open.
                let editing = self.is_open();
                self.enqueue(Screen::Add {
                    url: String::new(),
                    document: None,
                });
                if editing {
                    return vec![];
                }
            }
            Msg::Discover => self.screen = Some(Screen::Discover(Directory::new(feeds))),
            Msg::NewFolder => {
                self.screen = Some(Screen::Folder {
                    id: None,
                    name: String::new(),
                })
            }
            Msg::Manage(OwnedScope::Feed(id)) => {
                let Some(item) = feed(&id) else { return vec![] };
                self.screen = Some(Screen::Feed(EditFeed::new(item, folders)));
            }
            Msg::Manage(OwnedScope::Folder(id)) => {
                let Some(item) = folder(id) else {
                    return vec![];
                };
                self.screen = Some(Screen::Folder {
                    id: Some(id),
                    name: item.name.clone(),
                });
            }
            Msg::Input(value) => {
                match self.screen.as_mut() {
                    Some(Screen::Add { url, .. }) => *url = value,
                    Some(Screen::Discover(directory)) => directory.query = value,
                    Some(Screen::Folder { name, .. }) => *name = value,
                    Some(Screen::Feed(item)) => item.name = value,
                    _ => {}
                }
                return vec![];
            }
            Msg::PickFeed(index) => {
                if let Some(Screen::Discover(directory)) = &mut self.screen
                    && index < ENTRIES.len()
                    && !directory.subscribed[index]
                {
                    directory.chosen[index] = !directory.chosen[index];
                }
                return vec![];
            }
            Msg::ChooseCandidate(index) => {
                if let Some(Screen::Candidates { items, selected }) = &mut self.screen
                    && index < items.len()
                {
                    *selected = index;
                }
                return vec![];
            }
            Msg::ChooseFolder(index) => {
                if let Some(Screen::Feed(item)) = &mut self.screen
                    && index < item.folders.len()
                {
                    item.selected = index;
                }
                return vec![];
            }
            Msg::RefreshFeed => {
                if let Some(Screen::Feed(item)) = &self.screen {
                    let command = Network::RefreshFeed(item.id.clone());
                    self.dismiss();
                    return vec![Effect::Network(command)];
                }
                return vec![];
            }
            Msg::Unsubscribe(id) => {
                let Some(item) = feed(&id) else { return vec![] };
                self.screen = Some(Screen::Confirm {
                    title: "Unsubscribe?",
                    label: "Unsubscribe",
                    detail: format!(
                        "Remove {} and all its saved articles from this device? This can’t be undone.",
                        item.display_name
                    ),
                    command: Storage::RemoveFeed(id),
                });
                return vec![];
            }
            Msg::DeleteFolder => {
                if let Some(Screen::Folder { id: Some(id), .. }) = &self.screen
                    && let Some(item) = folder(*id)
                {
                    self.screen = Some(Screen::Confirm {
                        title: "Delete folder?",
                        label: "Delete Folder",
                        detail: format!(
                            "Feeds in “{}” will move to Unfiled. Your articles and subscriptions will stay in the library.",
                            item.name
                        ),
                        command: Storage::DeleteFolder(*id),
                    });
                }
                return vec![];
            }
            Msg::UnstarAll => {
                self.screen = Some(Screen::Confirm {
                    title: "Unstar every article?", label: "Unstar All",
                    detail: "This removes every star in your library. Older articles may then expire under the retention policy.".into(),
                    command: Storage::UnstarAll,
                });
                return vec![];
            }
            Msg::MarkRead(scope) => {
                let location = match &scope {
                    OwnedScope::Library | OwnedScope::Unread => "all feeds".to_string(),
                    OwnedScope::Starred => "Starred".to_string(),
                    OwnedScope::Feed(id) => feed(id)
                        .map_or_else(|| "this feed".into(), |item| item.display_name.clone()),
                    OwnedScope::Folder(id) => {
                        folder(*id).map_or_else(|| "this folder".into(), |item| item.name.clone())
                    }
                };
                self.screen = Some(Screen::Confirm {
                    title: "Mark all as read?",
                    label: "Mark as Read",
                    detail: format!("This marks every unread article in {location} as read."),
                    command: Storage::MarkAllRead(scope),
                });
                return vec![];
            }
            Msg::Submit => return self.save_library(feeds),
            _ => return vec![],
        }
        vec![focus()]
    }

    fn save_library(&mut self, feeds: &[FeedRecord]) -> Vec<Effect> {
        let Some(screen) = self.screen.as_mut() else {
            return vec![];
        };
        let mut effects = Vec::new();
        match screen {
            Screen::Add { url, document } => {
                let Some(url) = web_url(url) else {
                    return effects;
                };
                effects.push(if let Some(document) = document.take() {
                    Effect::Storage(Storage::ImportFeedDocument { url, document })
                } else {
                    Effect::Network(Network::AddFeed(url))
                });
            }
            Screen::Discover(directory) => {
                let ids = discover_feeds::subscribed_ids(feeds);
                let entries: Vec<_> = ENTRIES
                    .iter()
                    .enumerate()
                    .filter(|(index, entry)| {
                        directory.chosen[*index] && !discover_feeds::is_subscribed(entry, &ids)
                    })
                    .map(|(_, item)| (item.name.to_owned(), item.feed_url.to_owned()))
                    .collect();
                if entries.is_empty() {
                    return effects;
                }
                effects.push(Effect::Network(Network::AddDiscoveredFeeds(entries)));
            }
            Screen::Candidates { items, selected } => {
                let Some((url, _)) = items.get(*selected) else {
                    return effects;
                };
                effects.push(Effect::Network(Network::AddFeed(url.clone())));
            }
            Screen::Folder { id, name } => {
                let name = name.trim().to_owned();
                if !(1..=1000).contains(&name.len()) {
                    return effects;
                }
                effects.push(Effect::Storage(match *id {
                    Some(id) => Storage::RenameFolder { id, name },
                    None => Storage::CreateFolder(name),
                }));
            }
            Screen::Feed(item) => {
                let name = item.name.trim();
                if name.len() > 1000 {
                    return effects;
                }
                let name = (!name.is_empty()).then(|| name.to_owned());
                if let Some(feed) = feeds.iter().find(|feed| feed.stable_id == item.id) {
                    if name != feed.custom_name {
                        effects.push(Effect::Storage(Storage::RenameFeed {
                            id: item.id.clone(),
                            name,
                        }));
                    }
                    let folder_id = item.folders[item.selected].0;
                    if folder_id != feed.folder_id {
                        effects.push(Effect::Storage(Storage::MoveFeed {
                            id: item.id.clone(),
                            folder_id,
                        }));
                    }
                }
            }
            Screen::Confirm { .. } => {
                if let Some(Screen::Confirm { command, .. }) = self.screen.take() {
                    effects.push(Effect::Storage(command));
                }
            }
            _ => return effects,
        }
        self.dismiss();
        effects
    }
}
