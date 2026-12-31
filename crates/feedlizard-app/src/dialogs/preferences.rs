use super::*;
use crate::reading::{Density, PageTurn, ReaderStyle};
use ashpd::desktop::file_chooser::{FileFilter, OpenFileRequest, SaveFileRequest};

const MINUTES: [u32; 5] = [0, 15, 30, 60, 120];
const INTERVALS: [&str; 5] = ["Manual", "15 minutes", "30 minutes", "1 hour", "2 hours"];
const APPEARANCES: [&str; 5] = [
    "System",
    "Light",
    "Dark",
    "Light · High contrast",
    "Dark · High contrast",
];
const SUPPORT: Option<&str> = option_env!("FEEDLIZARD_SUPPORT_LIGHTNING_ADDRESS");

pub(super) struct Settings {
    pub text_size: u16,
    pub style: ReaderStyle,
    pub appearance: u8,
    pub refresh_minutes: u32,
}

async fn choose_file(export: bool) -> Msg {
    let filter = FileFilter::new("Subscriptions")
        .glob("*.opml")
        .glob("*.xml")
        .glob("*.OPML")
        .glob("*.XML");
    let request = if export {
        SaveFileRequest::default()
            .title("Export OPML")
            .accept_label("Export")
            .current_name("FeedLizard Subscriptions.opml")
            .filter(filter)
            .send()
            .await
    } else {
        OpenFileRequest::default()
            .title("Import OPML")
            .accept_label("Import")
            .filter(filter)
            .filter(FileFilter::new("All files").glob("*"))
            .send()
            .await
    };
    let path = match request.and_then(|request| request.response()) {
        Ok(files) => {
            let Some(uri) = files.uris().first() else {
                return Msg::FileChosen { export, path: None };
            };
            let Some(path) = url::Url::parse(uri.as_str())
                .ok()
                .and_then(|url| url.to_file_path().ok())
            else {
                return Msg::FileError;
            };
            Some(path)
        }
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => None,
        Err(_) => return Msg::FileError,
    };
    Msg::FileChosen { export, path }
}

pub(super) fn pick_file(export: bool) -> Effect {
    Effect::Task(Task::perform(choose_file(export), std::convert::identity))
}

fn choice(
    label: &'static str,
    labels: &'static [&'static str],
    index: usize,
    pick: impl Fn(usize) -> Msg + Send + Sync + 'static,
) -> Element<'static, Msg> {
    w::Row::new()
        .align_y(Alignment::Center)
        .spacing(8)
        .push(text::body(label).width(Fill))
        .push(w::dropdown(labels, Some(index), pick))
        .into()
}

fn version() -> String {
    env!("CARGO_PKG_VERSION")
        .replace("-beta.", " Beta ")
        .replace("-rc.", " RC ")
}

impl Settings {
    pub(super) fn view(&self) -> Element<'static, Msg> {
        let interval = MINUTES
            .iter()
            .position(|minutes| *minutes == self.refresh_minutes)
            .unwrap_or_default();
        let style = self.style;
        let size = w::Row::new()
            .align_y(Alignment::Center)
            .spacing(10)
            .push(text::body("Article text").width(Fill))
            .push(text::heading(format!("{}%", self.text_size)))
            .push(
                button::text("Reset")
                    .on_press_maybe((self.text_size != 100).then_some(Msg::TextSize(100))),
            );
        let mut content = w::Column::new().spacing(12).width(Fill)
            .push(text::heading("Reading"))
            .push(choice("Appearance", &APPEARANCES, self.appearance.into(), Msg::Appearance))
            .push(choice("Typeface", &["Sans serif", "Serif"], style.serif as usize, move |i| Msg::Style(ReaderStyle { serif: i==1, ..style })))
            .push(choice("Paper", &["Match app", "Sepia"], style.sepia as usize, move |i| Msg::Style(ReaderStyle { sepia: i==1, ..style })))
            .push(choice("Line spacing", &["Compact", "Regular", "Relaxed"], style.spacing as usize, move |i| Msg::Style(ReaderStyle { spacing: Density::ALL[i], ..style })))
            .push(choice("Margins", &["Narrow", "Regular", "Wide"], style.margins as usize, move |i| Msg::Style(ReaderStyle { margins: Density::ALL[i], ..style })))
            .push(choice("Page Turn Animation", &["Lightweight", "Realistic", "Instant"], style.turn as usize, move |i| Msg::Style(ReaderStyle { turn: PageTurn::ALL[i], ..style })))
            .push(text::caption("Drag an outer page edge to turn it. Reduced motion uses instant turns."))
            .push(size)
            .push(w::slider(80u16..=160, self.text_size, Msg::TextSize).step(5u16))
            .push(w::divider::horizontal::light())
            .push(text::heading("Library"))
            .push(choice("Refresh feeds", &INTERVALS, interval, Msg::Interval))
            .push(text::caption("Refreshes add stories from the last 30 days. Older articles already in your library can stay longer."))
            .push(w::divider::horizontal::light())
            .push(button::standard("Feed health, offline reading and alerts…").on_press(Msg::Options))
            .push(button::standard("Back Up Library…").on_press(Msg::BackupFile))
            .push(text::caption("Unencrypted file with articles, history, feeds and preferences. Choose a new filename and keep it private."))
            .push(text::heading("Browser integration"))
            .push(button::standard("Connect Firefox…").leading_icon(w::icon::from_name("web-browser-symbolic")).on_press(Msg::Firefox))
            .push(text::heading("Subscriptions"))
            .push(text::body("Import feeds and folders from another reader or save a portable copy."))
            .push(w::Row::new().spacing(8)
                .push(button::standard("Import OPML").on_press(Msg::Import))
                .push(button::standard("Export OPML").on_press(Msg::Export)))
            .push(button::standard("Nostr Backup…").leading_icon(w::icon::from_name("changes-prevent-symbolic")).on_press(Msg::Nostr))
            .push(text::caption("Back up subscriptions or manually sync reading activity with your own key."))
            .push(w::divider::horizontal::light())
            .push(text::heading("Keyboard shortcuts"))
            .push(text::body("J / K   Next or previous article     Enter   Open\nM   Read or unread     S   Star     R   Refresh\n/   Search     Esc   Back     O   Open in browser\nF   Full article     F10   Focus     F11   Book view     ← / →   Turn page\nL   Save or remove from Read Later\nV   Switch list or magazine view\nCtrl + Shift + F   Filter articles\nCtrl + 4   Continue Reading\nCtrl + 5   Today     Ctrl + 6   Read Later\nCtrl + 7   Morning Edition\nCtrl + Shift + C   Copy article link"))
            .push(w::divider::horizontal::light())
            .push(text::heading(format!("FeedLizard {}", version())))
            .push(text::caption("Works locally without an account. No telemetry."));
        if let Some(address) = SUPPORT.filter(|address| !address.trim().is_empty()) {
            content = content
                .push(text::heading("Support FeedLizard"))
                .push(text::body(format!("Bitcoin Lightning · {address}")))
                .push(button::standard("Copy Address").on_press(Msg::CopyAddress));
        }
        sheet("Preferences", content, 642.0)
            .secondary_action(close())
            .into()
    }

    pub(super) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Style(style) => {
                self.style = style;
                vec![Effect::Style(style)]
            }
            Msg::TextSize(value) => {
                self.text_size = (value.clamp(80, 160) + 2) / 5 * 5;
                vec![Effect::TextSize(self.text_size)]
            }
            Msg::Appearance(index) if index < APPEARANCES.len() => {
                self.appearance = index as u8;
                vec![Effect::Appearance(self.appearance)]
            }
            Msg::Interval(index) if index < MINUTES.len() => {
                self.refresh_minutes = MINUTES[index];
                vec![Effect::RefreshMinutes(self.refresh_minutes)]
            }
            Msg::CopyAddress => {
                if let Some(address) = SUPPORT {
                    return vec![
                        Effect::Task(clipboard::write(address.to_owned())),
                        Effect::Toast("Lightning address copied".into()),
                    ];
                }
                vec![]
            }
            _ => vec![],
        }
    }
}
