//! COSMIC dialogs. Dialog state lives here, while database, network and
//! credential operations always go through the application's existing workers.
mod filters;
mod firefox;
mod library;
pub use filters::Rule;
mod nostr;
mod options;
mod preferences;
mod topics;
mod welcome;

use crate::{
    discover_feeds::{self, ENTRIES},
    network_worker::Command as Network,
    nostr_worker::{Command as Nostr, Event as NostrEvent, SnapshotSummary},
    worker::{Command as Storage, OwnedScope},
};
use cosmic::{
    Element,
    iced::{Alignment, Length::Fill, Task, clipboard},
    widget::{self as w, button, text},
};
use feedlizard_storage::{FeedRecord, FolderRecord};
use std::{collections::VecDeque, path::PathBuf};
use zeroize::Zeroizing;

pub use welcome::{empty, reader_welcome, welcome};

pub enum Effect {
    OpenExtension(String),
    OpenFeed(String),
    Options(options::Options),
    Storage(Storage),
    Filter(Box<feedlizard_storage::SmartFolder>),
    Network(Network),
    Nostr(Nostr),
    Task(Task<Msg>),
    Toast(String),
    TextSize(u16),
    Style(crate::reading::ReaderStyle),
    Appearance(u8),
    RefreshMinutes(u32),
    Library,
    Refresh,
}

#[derive(Clone)]
pub enum Msg {
    Firefox,
    InstallFirefox,
    FirefoxChecked(u64, Result<String, &'static str>),
    CopyFirefoxUrl,
    ClearHistory,
    Shortcuts,
    Options,
    Favorite(bool),
    Notify(bool),
    RemoveAll(String),
    Retry(String),
    OfflineImages(bool),
    Retries(bool),
    Alerts(bool),
    Terms(String),
    Previews(bool),
    BackupFile,
    Snapshot(PathBuf),
    Add,
    Discover,
    NewFolder,
    Rule(Rule),
    Manage(OwnedScope),
    Unsubscribe(String),
    Settings {
        text_size: u16,
        style: crate::reading::ReaderStyle,
        appearance: u8,
        refresh_minutes: u32,
    },
    Import,
    Export,
    Nostr,
    MarkRead(OwnedScope),
    UnstarAll,
    Close,
    Submit,
    Input(String),
    ChooseFolder(usize),
    DeleteFolder,
    RefreshFeed,
    Topic(Option<&'static str>),
    TopicScroll(f32),
    PickFeed(usize),
    ChooseCandidate(usize),
    Library,
    Refresh,
    TextSize(u16),
    Style(crate::reading::ReaderStyle),
    Appearance(usize),
    Interval(usize),
    CopyAddress,
    FileChosen {
        export: bool,
        path: Option<PathBuf>,
    },
    FileError,
    Generate,
    Existing,
    KeyInput(Zeroizing<String>),
    Reveal,
    CopyKey,
    Saved(bool),
    RemoveKey,
    SyncReading,
    BackUp,
    Restore,
    Preview(usize),
    Older,
}

// Never forward typed secrets, subscription URLs or local paths to the
// application's debug log or an iced message inspector.
impl std::fmt::Debug for Msg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Dialog")
            .field(&std::mem::discriminant(self))
            .finish()
    }
}

#[derive(Default)]
pub struct Dialogs {
    screen: Option<Screen>,
    // Late discovery and file-open responses must not replace a key, an edit
    // in progress, or a second document that also needs a subscription URL.
    pending: VecDeque<Screen>,
    waiting_for_nostr: bool,
    firefox_check: u64,
}

enum Screen {
    Firefox(firefox::Setup),
    Shortcuts,
    Options(options::Options),
    Add {
        review: bool,
        url: String,
        document: Option<String>,
    },
    Discover(library::Directory),
    Candidates {
        items: Vec<(String, Option<String>)>,
        selected: usize,
    },
    Folder {
        id: Option<i64>,
        name: String,
    },
    Feed(library::EditFeed),
    Filters(Box<filters::Editor>),
    Settings(preferences::Settings),
    Confirm {
        title: &'static str,
        detail: String,
        label: &'static str,
        command: Storage,
    },
    Backup(nostr::Backup),
}

fn field_id() -> w::Id {
    w::Id::new("feedlizard-dialog-field")
}

fn focus() -> Effect {
    Effect::Task(w::text_input::focus(field_id()))
}

fn sheet<'a>(
    title: &'static str,
    content: impl Into<Element<'a, Msg>>,
    height: f32,
) -> w::Dialog<'a, Msg> {
    // Give overflow to the central control so the action row remains available
    // in split-screen layouts and small windows.
    w::dialog()
        .title(title)
        .width(504.0)
        .max_height(height)
        .control(
            w::scrollable(w::container(content).width(Fill).padding([2, 8]))
                .id("dialog-scroll")
                .height(Fill),
        )
        .secondary_action(button::standard("Cancel").on_press(Msg::Close))
}

fn submit(label: impl Into<String>, enabled: bool) -> Element<'static, Msg> {
    button::suggested(label.into())
        .on_press_maybe(enabled.then_some(Msg::Submit))
        .into()
}

fn close() -> Element<'static, Msg> {
    button::standard("Close").on_press(Msg::Close).into()
}

impl Dialogs {
    pub fn showing_shortcuts(&self) -> bool {
        matches!(self.screen, Some(Screen::Shortcuts))
    }

    pub fn is_open(&self) -> bool {
        self.screen.is_some()
    }

    fn enqueue(&mut self, screen: Screen) {
        if self.is_open() {
            self.pending.push_back(screen);
        } else {
            self.screen = Some(screen);
        }
    }

    fn dismiss(&mut self) {
        self.screen = self.pending.pop_front();
    }

    pub fn review_feed(&mut self, url: String) {
        let same = |s: &Screen| matches!(s,Screen::Add{url:other,review:true,..} if other==&url);
        if self.pending.len() < 8 && !self.screen.iter().chain(&self.pending).any(same) {
            self.enqueue(Screen::Add {
                review: true,
                url,
                document: None,
            });
        }
    }

    pub fn missing_url(&mut self, document: String) {
        self.enqueue(Screen::Add {
            url: String::new(),
            document: Some(document),
            review: false,
        });
    }

    pub fn candidates(&mut self, items: Vec<(String, Option<String>)>) {
        self.enqueue(Screen::Candidates { items, selected: 0 });
    }

    pub fn view(&self, feeds: &[FeedRecord]) -> Option<Element<'_, Msg>> {
        Some(match self.screen.as_ref()? {
            Screen::Shortcuts => shortcuts(),
            Screen::Firefox(setup) => setup.view(),
            Screen::Filters(editor) => editor.view(),
            Screen::Options(o) => o.view(),
            Screen::Settings(settings) => settings.view(),
            Screen::Backup(backup) => backup.view(),
            screen => library::view(screen, feeds),
        })
    }

    pub fn update(
        &mut self,
        msg: Msg,
        feeds: &[FeedRecord],
        folders: &[FolderRecord],
    ) -> Vec<Effect> {
        match msg {
            Msg::Close => self.dismiss(),
            Msg::Shortcuts => self.enqueue(Screen::Shortcuts),
            Msg::Firefox|Msg::FirefoxChecked(..)|Msg::InstallFirefox|Msg::CopyFirefoxUrl=>return self.firefox(msg),
            Msg::ClearHistory => self.enqueue(Screen::Confirm {
                title:"Clear reading history?",label:"Clear History",
                detail:"This removes your recent visits and last session on this device. Articles, bookmarks and reading positions are kept.".into(),
                command:Storage::ClearHistory,
            }),
            Msg::Favorite(v) => {
                if let Some(Screen::Feed(f)) = &mut self.screen {
                    f.favorite = v
                }
            }
            Msg::Notify(v) => {
                if let Some(Screen::Feed(f)) = &mut self.screen {
                    f.notify = v
                }
            }
            Msg::RemoveAll(id) => {
                if matches!(&self.screen,Some(Screen::Confirm{command:Storage::Archive(selected),..}) if selected==&id)
                {
                    self.dismiss();
                    return vec![Effect::Storage(Storage::RemoveFeed(id))];
                }
            }
            Msg::Options | Msg::Snapshot(_) => {}
            Msg::BackupFile => {
                self.dismiss();
                return vec![Effect::Task(Task::perform(
                    options::choose(),
                    std::convert::identity,
                ))];
            }
            Msg::Retry(id) => {
                if matches!(self.screen, Some(Screen::Options(_)))
                    && feeds
                        .iter()
                        .any(|f| f.stable_id == id && f.consecutive_failures > 0)
                {
                    return vec![Effect::Network(Network::RefreshFeed(id))];
                }
            }
            Msg::OfflineImages(_)
            | Msg::Retries(_)
            | Msg::Alerts(_)
            | Msg::Terms(_)
            | Msg::Previews(_) => {
                if let Some(Screen::Options(o)) = &mut self.screen {
                    o.change(msg)
                }
            }
            Msg::Submit if matches!(self.screen, Some(Screen::Options(_))) => {
                if let Some(Screen::Options(o)) = self.screen.take() {
                    self.dismiss();
                    return vec![Effect::Options(o)];
                }
            }
            Msg::Rule(rule) => return self.rule(rule),
            Msg::Submit if matches!(self.screen, Some(Screen::Filters(_))) => {
                return self.rule(Rule::Apply);
            }
            Msg::Library => return vec![Effect::Library],
            Msg::Refresh => return vec![Effect::Refresh],
            Msg::Import | Msg::Export => {
                if matches!(self.screen, Some(Screen::Settings(_))) {
                    self.dismiss();
                }
                return vec![preferences::pick_file(matches!(msg, Msg::Export))];
            }
            Msg::FileChosen {
                export,
                path: Some(path),
            } => {
                let command = if export {
                    Storage::ExportOpml(path)
                } else {
                    Storage::ImportOpml(path)
                };
                return vec![Effect::Storage(command)];
            }
            Msg::FileChosen { path: None, .. } => {}
            Msg::FileError => {
                return vec![Effect::Toast(
                "Couldn’t open the system file chooser. Check the desktop portal and try again."
                    .into(),
            )];
            }
            Msg::Settings {
                text_size,
                style,
                appearance,
                refresh_minutes,
            } => {
                self.enqueue(Screen::Settings(preferences::Settings {
                    text_size,
                    style,
                    appearance,
                    refresh_minutes,
                }));
            }
            Msg::Nostr => {
                if self.waiting_for_nostr {
                    return vec![Effect::Toast(
                        "A Nostr operation is already in progress.".into(),
                    )];
                }
                return self.send_nostr(Nostr::Status);
            }
            Msg::Submit if matches!(self.screen, Some(Screen::Backup(_))) => {
                return self.backup_update(msg);
            }
            Msg::Add
            | Msg::NewFolder
            | Msg::Discover
            | Msg::Manage(_)
            | Msg::Unsubscribe(_)
            | Msg::MarkRead(_)
            | Msg::UnstarAll
            | Msg::Topic(_)
            | Msg::TopicScroll(_)
            | Msg::PickFeed(_)
            | Msg::ChooseFolder(_)
            | Msg::DeleteFolder
            | Msg::RefreshFeed
            | Msg::ChooseCandidate(_)
            | Msg::Input(_)
            | Msg::Submit => return self.library_update(msg, feeds, folders),
            Msg::Style(_)
            | Msg::TextSize(_)
            | Msg::Interval(_)
            | Msg::Appearance(_)
            | Msg::CopyAddress => {
                if let Some(Screen::Settings(settings)) = self.screen.as_mut() {
                    return settings.update(msg);
                }
            }
            _ => return self.backup_update(msg),
        }
        vec![]
    }
}

#[cfg(test)]
mod tests;

fn shortcuts() -> Element<'static, Msg> {
    let mut body = w::Column::new().spacing(10).width(Fill);
    for (title, entries) in [
        (
            "Reading",
            &[
                ("J  /  K", "Next or previous story"),
                ("←  /  →", "Turn pages"),
                ("G", "Preview pages, then type a page number"),
                ("Home  /  End", "Preview first or last page"),
                ("Enter  /  Esc", "Jump to preview or cancel"),
                ("Ctrl + Z", "Undo a page jump"),
                ("Ctrl + F", "Find in article"),
                ("F3  /  Shift + F3", "Next or previous match"),
                ("C", "Contents"),
                ("F", "Full article or feed text"),
                ("F10  /  F11", "Focus or Book View"),
                ("Ctrl +  + / − / 0", "Larger, smaller or reset"),
                ("Esc", "Close or go back"),
            ][..],
        ),
        (
            "Library",
            &[
                ("/", "Search all articles"),
                ("S  /  M  /  L", "Star, toggle read or save for later"),
                ("V", "Switch layout"),
                ("Ctrl + 1 / 2 / 3", "Unread, Library or Starred"),
                ("Ctrl + 4 / 5 / 6", "Continue Reading, Today or Read Later"),
                ("Ctrl + 7 / 8", "Morning Edition or History"),
                ("Ctrl + Shift + F", "Filters and smart folders"),
                ("R", "Refresh feeds"),
            ][..],
        ),
        (
            "Image viewer",
            &[
                ("Ctrl + S", "Save image"),
                ("Ctrl +  + / − / 0", "Zoom in, out or reset"),
                ("Arrow keys", "Pan the enlarged image"),
            ][..],
        ),
        (
            "FeedLizard",
            &[
                ("Ctrl + N / D", "Add or discover feeds"),
                ("Ctrl + O", "Import OPML"),
                ("Ctrl + ,", "Preferences"),
                ("?  /  F1", "Keyboard shortcuts"),
            ][..],
        ),
    ] {
        body = body.push(text::heading(title).class(cosmic::theme::Text::Accent));
        for &(keys, description) in entries {
            body = body.push(
                w::Row::new()
                    .align_y(Alignment::Center)
                    .spacing(12)
                    .push(w::container(text::caption_heading(keys)).width(136))
                    .push(text::body(description).width(Fill)),
            );
        }
    }
    sheet(
        "Keyboard shortcuts",
        w::container(body)
            .width(Fill)
            .id(w::Id::new("keyboard-guide")),
        580.,
    )
    .secondary_action(close())
    .into()
}
