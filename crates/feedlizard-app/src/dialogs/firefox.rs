// SPDX-License-Identifier: MPL-2.0
//! Opt-in installation. Fetch only the published update index, never page or feed data.
use super::*;
use feedlizard_network::{FetchOutcome, FetchPolicy, HttpClient, NetworkErrorKind};
use std::time::Duration;

const RELEASE: &str = "https://github.com/fagioli/FeedLizard-COSMIC/releases/download/firefox";
const ID: &str = "feedlizard@fagioli.github.io";
const UNAVAILABLE: &str =
    "The signed extension isn’t available yet. You can still paste a site address into Add a Feed.";
const OFFLINE: &str = "Couldn’t reach the extension download. Check your connection and try again.";

#[derive(Default)]
pub(super) enum Setup {
    #[default]
    Ready,
    Checking(u64),
    Download(String),
    Failed(&'static str),
}

impl Setup {
    pub fn view(&self) -> Element<'_, Msg> {
        let mut content=w::Column::new().spacing(12)
            .push(text::body("Find RSS, Atom and JSON feeds from the Firefox toolbar, or right-click a link and choose “Open in FeedLizard”."))
            .push(text::caption("Only the address you choose goes to FeedLizard. You review it before subscribing."));
        let (label, enabled) = match self {
            Self::Ready => {
                content=content.push(text::body("Firefox will ask for your approval. You can also connect later in Preferences."));
                ("Install Extension", true)
            }
            Self::Checking(_) => ("Checking…", false),
            Self::Failed(error) => {
                content = content.push(text::body(*error));
                ("Try Again", true)
            }
            Self::Download(_) => {
                content=content.push(text::body("If Firefox saves the download, open about:addons and choose Install Add-on From File from the gear menu."))
                    .push(button::text("Copy download link").on_press(Msg::CopyFirefoxUrl));
                ("Open Download", true)
            }
        };
        sheet(
            "Connect Firefox",
            content,
            if matches!(self, Self::Download(_)) {
                380.
            } else {
                344.
            },
        )
        .primary_action(
            button::suggested(label).on_press_maybe(enabled.then_some(Msg::InstallFirefox)),
        )
        .secondary_action(
            button::standard(if matches!(self, Self::Download(_)) {
                "Done"
            } else {
                "Maybe Later"
            })
            .on_press(Msg::Close),
        )
        .into()
    }
}

impl Dialogs {
    pub(super) fn firefox(&mut self, msg: Msg) -> Vec<Effect> {
        if matches!(msg, Msg::Firefox) {
            if matches!(self.screen, Some(Screen::Settings(_))) {
                self.screen = Some(Screen::Firefox(Setup::Ready));
            } else {
                self.enqueue(Screen::Firefox(Setup::Ready));
            }
            return vec![];
        }
        let Some(Screen::Firefox(state)) = &mut self.screen else {
            return vec![];
        };
        match msg {
            Msg::InstallFirefox => {
                match state {
                    Setup::Checking(_) => return vec![],
                    Setup::Download(url) => return vec![Effect::OpenExtension(url.clone())],
                    _ => (),
                }
                self.firefox_check += 1;
                let n = self.firefox_check;
                *state = Setup::Checking(n);
                return vec![Effect::Task(Task::perform(download_url(), move |r| {
                    Msg::FirefoxChecked(n, r)
                }))];
            }
            Msg::FirefoxChecked(n, result) if matches!(state,Setup::Checking(pending) if *pending==n) => {
                match result {
                    Ok(url) => {
                        *state = Setup::Download(url.clone());
                        return vec![Effect::OpenExtension(url)];
                    }
                    Err(e) => *state = Setup::Failed(e),
                }
            }
            Msg::CopyFirefoxUrl => {
                if let Setup::Download(url) = state {
                    return vec![
                        Effect::Task(clipboard::write(url.clone())),
                        Effect::Toast("Download link copied".into()),
                    ];
                }
            }
            _ => (),
        }
        vec![]
    }
}

async fn download_url() -> Result<String, &'static str> {
    let policy = FetchPolicy {
        request_timeout: Duration::from_secs(10),
        max_feed_bytes: 65536,
        max_attempts: 1,
        ..Default::default()
    };
    let client = HttpClient::new(policy).map_err(|_| OFFLINE)?;
    let result = client
        .fetch_feed(
            &format!("{RELEASE}/updates.json"),
            &Default::default(),
            &Default::default(),
        )
        .await;
    match result {
        Ok(FetchOutcome::Modified(response)) => release_link(&response.body).ok_or(UNAVAILABLE),
        Err(e) if e.kind == NetworkErrorKind::NotFound => Err(UNAVAILABLE),
        _ => Err(OFFLINE),
    }
}

// The index cannot redirect the browser to arbitrary URLs. The release
// script emits a single, versioned file and Firefox verifies its signature.
fn release_link(raw: &str) -> Option<String> {
    let data: serde_json::Value = serde_json::from_str(raw).ok()?;
    let entry = &data["addons"][ID]["updates"][0];
    let v = entry["version"].as_str()?;
    if v.len() > 32
        || v.split('.').count() != 3
        || !v
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let url = format!("{RELEASE}/feedlizard-{v}.xpi");
    (entry["update_link"].as_str()? == url).then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_expected_extension_asset_can_open() {
        let index = |link: &str| {
            serde_json::json!({"addons":{(ID):{"updates":[{"version":"0.1.0","update_link":link}]}}}).to_string()
        };
        let link = format!("{RELEASE}/feedlizard-0.1.0.xpi");
        assert_eq!(release_link(&index(&link)), Some(link));
        assert_eq!(
            release_link(&index("https://other.invalid/download.xpi")),
            None
        );
        assert_eq!(release_link("not an update manifest"), None);
    }
}
