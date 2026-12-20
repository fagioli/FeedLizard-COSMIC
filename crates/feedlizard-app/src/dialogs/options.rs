use super::*;
use ashpd::desktop::file_chooser::SaveFileRequest;

pub struct Options {
    pub images: bool,
    pub retry: bool,
    pub alerts: bool,
    pub keywords: String,
    pub preview: bool,
    broken: Vec<(String, String, String)>,
}

pub(super) fn health(f: &FeedRecord) -> String {
    let why = crate::network_worker::feed_problem(f.last_http_status);
    format!(
        "{} · {why}",
        if f.consecutive_failures == 1 {
            "1 failed attempt".into()
        } else {
            format!("{} failed attempts", f.consecutive_failures)
        }
    )
}
fn failures(feeds: &[FeedRecord]) -> Vec<(String, String, String)> {
    feeds
        .iter()
        .filter(|f| f.consecutive_failures > 0)
        .map(|f| (f.stable_id.clone(), f.display_name.clone(), health(f)))
        .collect()
}
impl Dialogs {
    pub fn update_health(&mut self, feeds: &[FeedRecord]) {
        if let Some(Screen::Options(current)) = &mut self.screen {
            current.broken = failures(feeds);
        }
    }
    pub fn options(&mut self, p: &crate::desktop::Preferences, feeds: &[FeedRecord]) {
        self.screen = Some(Screen::Options(Options {
            images: p.cache_images,
            retry: p.retry_offline,
            alerts: p.favorite_alerts,
            keywords: p.keywords.clone(),
            preview: p.preview,
            broken: failures(feeds),
        }));
    }
}
impl Options {
    pub(super) fn change(&mut self, m: Msg) {
        match m {
            Msg::OfflineImages(b) => self.images = b,
            Msg::Retries(b) => self.retry = b,
            Msg::Previews(b) => self.preview = b,
            Msg::Alerts(b) => self.alerts = b,
            Msg::Terms(s) => self.keywords = s.chars().take(300).collect(),
            _ => (),
        }
    }
    pub(super) fn view(&self) -> Element<'_, Msg> {
        let mut body = w::Column::new()
            .width(Fill)
            .spacing(12)
            .push(text::heading("Read Later"))
            .push(
                w::checkbox(self.retry)
                    .label("Retry missing articles while the reader is open")
                    .on_toggle(Msg::Retries),
            )
            .push(
                w::checkbox(self.images)
                    .label("Cache images with new downloads")
                    .on_toggle(Msg::OfflineImages),
            );
        body = body
            .push(text::caption(
                "Downloads contact publishers. Cached images may expire.",
            ))
            .push(w::divider::horizontal::light())
            .push(text::heading("Desktop alerts"))
            .push(
                w::checkbox(self.alerts)
                    .label("Notify me about favorite feeds")
                    .on_toggle(Msg::Alerts),
            )
            .push(
                w::text_input("Headline keywords, separated by commas", &self.keywords)
                    .on_input(Msg::Terms),
            );
        body = body
            .push(text::caption(
                "Alerts run during automatic refresh. Pick individual feeds in Manage Feed.",
            ))
            .push(w::divider::horizontal::light())
            .push(text::heading("COSMIC panel"))
            .push(
                w::checkbox(self.preview)
                    .label("Share latest unread titles")
                    .on_toggle(Msg::Previews),
            );
        body = body
            .push(text::caption(
                "Other apps in this desktop session can see up to three headlines.",
            ))
            .push(w::divider::horizontal::light())
            .push(text::heading("Feed health"));
        if self.broken.is_empty() {
            body = body.push(text::body("No recent failures reported."));
        }
        for (id, name, reason) in &self.broken {
            body = body
                .push(text::body(name.as_str()))
                .push(text::caption(reason.as_str()))
                .push(button::standard("Retry feed").on_press(Msg::Retry(id.clone())));
        }
        sheet("Library preferences", body, 630.)
            .primary_action(submit("Save", true))
            .into()
    }
}
pub async fn choose() -> Msg {
    let choice = SaveFileRequest::default()
        .title("Back Up Library")
        .current_name("FeedLizard.feedlizard")
        .send()
        .await
        .and_then(|r| r.response());
    match choice {
        Ok(files) => files
            .uris()
            .first()
            .and_then(|s| url::Url::parse(s.as_str()).ok())
            .and_then(|u| u.to_file_path().ok())
            .map_or(Msg::FileError, Msg::Snapshot),
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => Msg::Close,
        Err(_) => Msg::FileError,
    }
}
