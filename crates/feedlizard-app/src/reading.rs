// SPDX-License-Identifier: MPL-2.0
//! The article pane owns presentation state. The application handles storage,
//! network, clipboard and window operations in response to `Effect`.
mod pages;

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::HashMap,
};

use cosmic::iced::{
    Alignment, ContentFit, Font, Length, Size,
    advanced::text::{Shaping, Span, Wrapping},
    widget::{image::Handle, rich_text, span},
};
use cosmic::widget::{self, button, icon, text};
use cosmic::{Element, font, theme};
use feedlizard_reader::{Block, Document, Link, PageStyle};
use feedlizard_storage::{FullArticle, ReadingPosition};
use jiff::{Timestamp, tz::TimeZone};
use url::Url;

type Images = HashMap<String, Handle>;

#[derive(Debug, Clone)]
pub enum Msg {
    Back,
    Read,
    Star,
    Copy,
    Original,
    Link(String),
    FullText,
    Tools,
    Scroll,
    Pages,
    Book,
    Zoom(i16),
    Previous,
    Next,
    Up,
    Down,
    Progress(f32),
    Wheel(cosmic::iced::mouse::ScrollDelta),
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    None,
    Back,
    Read,
    Star,
    Copy(String),
    Open(String),
    Extract { id: String, url: String },
    Fullscreen(bool),
    DocumentChanged,
    ScrollBy(f32),
    ScrollTo(f32),
    SaveZoom(u16),
}

pub struct Reading {
    pub article: Option<FullArticle>,
    pub book: bool,
    pub zoom: u16,
    // The available width also depends on whether the sidebar is visible.
    pub compact: Cell<bool>,
    feed: Option<Story>,
    full: Option<Story>,
    showing_full: bool,
    alternate: Option<ReadingPosition>,
    loading: bool,
    failed: Option<String>,
    tools: bool,
    paged: bool,
    progress: f32,
    scroll_height: Cell<f32>,
    pages: RefCell<pages::Layout>,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            article: None,
            book: false,
            zoom: 100,
            compact: Cell::new(false),
            feed: None,
            full: None,
            showing_full: false,
            alternate: None,
            loading: false,
            failed: None,
            tools: false,
            paged: false,
            progress: 0.,
            scroll_height: Cell::new(480.),
            pages: RefCell::default(),
        }
    }
}

fn web_url(value: &str) -> bool {
    Url::parse(value).is_ok_and(|u| {
        matches!(u.scheme(), "https" | "http")
            && u.has_host()
            && u.username().is_empty()
            && u.password().is_none()
    })
}

struct Story {
    doc: Document,
    meta: String,
}

impl Story {
    fn new(article: &FullArticle, mut doc: Document) -> Self {
        // Some publishers lead with a picture before repeating their headline.
        let first_text = doc
            .blocks
            .iter()
            .position(|block| !matches!(block, Block::Image { .. }));
        if let Some(index) = first_text
            && matches!(doc.blocks[index].as_text(), Some((PageStyle::Heading(_), text, _))
                if text.split_whitespace().eq(article.title.split_whitespace()))
        {
            doc.blocks.remove(index);
        }
        // Only promote a feed thumbnail if the publisher hasn't supplied a
        // lead image. Keep the larger inline version's alternative text.
        if !matches!(doc.blocks.first(), Some(Block::Image { .. }))
            && let Some(url) = article.image_url.as_ref().filter(|s| web_url(s))
        {
            let image = doc
                .blocks
                .iter()
                .position(|b| matches!(b, Block::Image {url: u, ..} if u == url))
                .map(|i| doc.blocks.remove(i))
                .unwrap_or_else(|| Block::Image {
                    url: url.clone(),
                    alt: String::new(),
                });
            doc.blocks.insert(0, image);
        }
        let words = doc
            .blocks
            .iter()
            .filter_map(Block::as_text)
            .map(|(_, text, _)| text.split_whitespace().count())
            .sum::<usize>();
        if doc.blocks.is_empty() {
            doc.blocks.push(Block::Paragraph {
                text: "This feed includes a headline only.".into(),
                links: vec![],
            });
        }
        doc.blocks.insert(
            0,
            Block::Heading {
                level: 1,
                text: article.title.clone(),
            },
        );
        let mut meta = vec![];
        if let Some(author) = article
            .author
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != article.feed_name)
        {
            meta.push(author.to_owned());
        }
        let timestamp = article
            .published_at
            .or(article.updated_at)
            .unwrap_or(article.inserted_at);
        if let Ok(date) = Timestamp::from_second(timestamp) {
            meta.push(
                date.to_zoned_datetime(TimeZone::system())
                    .strftime("%b %-d, %Y")
                    .to_string(),
            );
        }
        if words >= 100 {
            meta.push(format!("{} min read", words.div_ceil(220)));
        }
        Self {
            doc,
            meta: meta.join("   ·   "),
        }
    }
}

impl Reading {
    /// Return the scroll position if this is the current, unchanged story.
    /// Read and star changes should not throw away a downloaded article or
    /// reset the page when returning from the compact story list.
    pub fn open(&mut self, article: FullArticle) -> Option<f32> {
        if let Some(current) = self.article.as_mut() {
            current.is_read = article.is_read;
            current.is_starred = article.is_starred;
            if *current == article {
                return Some(self.progress);
            }
        }
        let source = article
            .content
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or(article.summary.as_deref())
            .unwrap_or("");
        let base = article.url.as_deref().filter(|u| web_url(u));
        let doc = feedlizard_reader::parse_feed_html(source, base)
            .unwrap_or_else(|_| Document { blocks: vec![] });
        // Changing stories from a keyboard shortcut must not detach the
        // reader from a fullscreen window whose title bar is still hidden.
        *self = Self {
            zoom: self.zoom,
            book: self.book,
            paged: self.book,
            ..Self::default()
        };
        self.feed = Some(Story::new(&article, doc));
        self.article = Some(article);
        None
    }

    pub fn clear(&mut self) {
        *self = Self {
            zoom: self.zoom,
            ..Self::default()
        };
    }

    /// Restore a proportional offset after changing the font size. Paged
    /// modes already preserve their text position during reflow.
    pub fn scroll_progress(&self) -> Option<f32> {
        (self.article.is_some() && !self.paged && !self.book).then_some(self.progress)
    }

    fn story(&self) -> Option<&Story> {
        if self.showing_full {
            self.full.as_ref()
        } else {
            self.feed.as_ref()
        }
    }

    pub fn position(&self) -> (bool, ReadingPosition) {
        let pages = self.pages.borrow();
        (
            self.showing_full,
            ReadingPosition {
                progress: if self.paged {
                    pages.position()
                } else {
                    self.progress
                },
                paged: self.paged,
                anchor: if self.paged {
                    pages.saved_anchor()
                } else {
                    None
                },
            },
        )
    }

    pub fn resume(&mut self, feed: Option<ReadingPosition>, full: Option<ReadingPosition>) {
        self.alternate = full;
        self.restore_position(feed);
    }

    fn restore_position(&mut self, saved: Option<ReadingPosition>) {
        let saved = saved.unwrap_or(ReadingPosition {
            paged: self.paged,
            ..Default::default()
        });
        self.paged = self.book || saved.paged;
        self.progress = saved.progress;
        let pages = self.pages.get_mut();
        *pages = pages::Layout::default();
        if self.paged {
            pages.restore(saved.anchor, saved.progress);
        }
    }

    // Feed excerpts and extracted web pages are different documents. Keep
    // independent positions without re-fetching a site on startup.
    fn switch_document(&mut self) {
        let current = self.position().1;
        let other = self.alternate.replace(current);
        self.showing_full = !self.showing_full;
        self.restore_position(other);
    }

    /// Only replace the current document after a successful extraction.
    pub fn extracted(&mut self, id: &str, result: Result<Document, String>) -> bool {
        if !self.loading {
            return false;
        }
        let Some(article) = self.article.as_ref().filter(|a| a.stable_id == id) else {
            return false;
        };
        self.loading = false;
        match result {
            Ok(doc) if !doc.blocks.is_empty() => {
                self.full = Some(Story::new(article, doc));
                self.failed = None;
                self.switch_document();
                return true;
            }
            Ok(_) => self.failed = Some("No readable article text was found.".into()),
            Err(error) => self.failed = Some(error),
        }
        false
    }

    pub fn image_urls(&self) -> Vec<String> {
        let mut urls = vec![];
        if let Some(story) = self.story() {
            for block in &story.doc.blocks {
                if let Block::Image { url, .. } = block
                    && web_url(url)
                    && !urls.contains(url)
                {
                    urls.push(url.clone());
                    if urls.len() == 24 {
                        break;
                    }
                }
            }
        }
        urls
    }

    pub fn update(&mut self, msg: Msg) -> Effect {
        let Some(article) = self.article.as_ref() else {
            return Effect::None;
        };
        let url = || article.url.as_ref().filter(|u| web_url(u));
        match msg {
            Msg::Back if !self.book => Effect::Back,
            Msg::Read => Effect::Read,
            Msg::Star => Effect::Star,
            Msg::Copy => url().cloned().map_or(Effect::None, Effect::Copy),
            Msg::Original => url().cloned().map_or(Effect::None, Effect::Open),
            Msg::Link(target) if web_url(&target) => Effect::Open(target),
            Msg::FullText if !self.loading && self.full.is_some() => {
                self.switch_document();
                Effect::DocumentChanged
            }
            Msg::FullText if !self.loading => {
                let Some(link) = url() else {
                    return Effect::None;
                };
                self.loading = true;
                self.failed = None;
                Effect::Extract {
                    id: article.stable_id.clone(),
                    url: link.clone(),
                }
            }
            Msg::Tools => {
                self.tools = !self.tools;
                Effect::None
            }
            Msg::Book | Msg::Back => {
                if !self.paged {
                    self.pages.get_mut().seek(self.progress);
                    self.paged = true;
                }
                self.book = !self.book;
                self.tools = false;
                Effect::Fullscreen(self.book)
            }
            Msg::Scroll | Msg::Pages if !self.book => {
                let paged = matches!(msg, Msg::Pages);
                if paged == self.paged {
                    return Effect::None;
                }
                self.paged = paged;
                if paged {
                    self.pages.get_mut().seek(self.progress);
                    Effect::None
                } else {
                    self.progress = self.pages.get_mut().position();
                    Effect::ScrollTo(self.progress)
                }
            }
            Msg::Zoom(delta) => {
                self.zoom = if delta == 0 {
                    100
                } else {
                    self.zoom.saturating_add_signed(delta).clamp(80, 160)
                };
                Effect::SaveZoom(self.zoom)
            }
            Msg::Previous | Msg::Next | Msg::Up | Msg::Down => {
                let forward = matches!(msg, Msg::Next | Msg::Down);
                if self.book || self.paged {
                    self.pages.get_mut().turn(forward);
                    Effect::None
                } else {
                    let amount = if matches!(msg, Msg::Up | Msg::Down) {
                        52.
                    } else {
                        self.scroll_height.get() * 0.87
                    };
                    Effect::ScrollBy(if forward { amount } else { -amount })
                }
            }
            Msg::Progress(value) if value.is_finite() && !self.book && !self.paged => {
                self.progress = value.clamp(0., 1.);
                Effect::None
            }
            Msg::Wheel(delta) if self.book || self.paged => {
                self.pages.get_mut().wheel(delta);
                Effect::None
            }
            _ => Effect::None,
        }
    }

    pub fn view<'a>(&'a self, compact: bool, size: Size, images: &'a Images) -> Element<'a, Msg> {
        let (Some(article), Some(story)) = (&self.article, self.story()) else {
            return widget::container(
                widget::Column::new()
                    .align_x(Alignment::Center)
                    .spacing(14)
                    .push(icon::from_name("text-x-generic-symbolic").size(42))
                    .push(text::title4("Choose a story to read")),
            )
            .class(theme::Container::Primary)
            .center(Length::Fill)
            .into();
        };
        let narrow = size.width < 440.;
        let bar = self.toolbar(article, compact, size.width);
        // Keep the article in the same widget-tree slot when opening the
        // tools or showing a failed extraction, preserving the live scroll.
        let mut controls = widget::Column::new().push(bar);
        let mut height = size.height - 48.;
        if self.tools {
            controls = controls.push(self.tools(article, narrow));
            height -= 44.;
        }
        if let Some(error) = &self.failed {
            let row = widget::Row::new()
                .align_y(Alignment::Center)
                .spacing(8)
                .push(text::body("Full article unavailable").width(Length::Fill))
                .push(
                    button::text("Retry")
                        .tooltip(error.as_str())
                        .on_press(Msg::FullText),
                );
            controls = controls.push(widget::container(row).padding([4, 16]));
            height -= 44.;
        }
        let content = if self.book || self.paged {
            self.page_view(article, story, Size::new(size.width, height), images)
        } else {
            self.scroll_height.set(height.max(80.));
            self.scroll_view(article, story, size.width, images)
        };
        widget::container(widget::Column::new().push(controls).push(content))
            .class(if self.book {
                theme::Container::Background
            } else {
                theme::Container::Primary
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn toolbar(&self, article: &FullArticle, compact: bool, width: f32) -> Element<'_, Msg> {
        let mut bar = widget::Row::new()
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .spacing(4);
        if compact && !self.book {
            bar = bar.push(action("go-previous-symbolic", "Back to stories", Msg::Back));
        }
        if self.book {
            bar = bar.push(
                button::standard("Exit Book View")
                    .leading_icon(icon::from_name("view-restore-symbolic"))
                    .tooltip("Return to your library (Esc)")
                    .on_press(Msg::Back),
            );
        } else {
            for (label, selected, msg) in [
                ("Scroll", !self.paged, Msg::Scroll),
                ("Pages", self.paged, Msg::Pages),
            ] {
                let toggle = if selected {
                    button::standard(label)
                } else {
                    button::text(label)
                };
                bar = bar.push(
                    toggle
                        .padding([0, 8])
                        .description(if selected {
                            "Current reading mode"
                        } else {
                            "Switch reading mode"
                        })
                        .on_press(msg),
                );
            }
        }
        bar = bar.push(widget::space().width(Length::Fill));
        let has_url = article.url.as_ref().is_some_and(|u| web_url(u));
        if width >= 580. && has_url {
            bar = bar.push(self.full_button());
        } else if width >= 440. && has_url {
            bar = bar.push(self.full_icon());
        }
        if width >= 440. {
            bar = bar.push(read_action(article));
            if has_url {
                bar = bar.push(action(
                    "web-browser-symbolic",
                    "Open original in browser",
                    Msg::Original,
                ));
            }
        }
        let (star, label) = if article.is_starred {
            ("starred-symbolic", "Unstar story")
        } else {
            ("non-starred-symbolic", "Star story")
        };
        bar = bar.push(
            button::icon(crate::symbols::symbol(star))
                .name(label)
                .tooltip(label)
                .selected(article.is_starred)
                .on_press(Msg::Star),
        );
        if !self.book {
            bar = bar.push(action(
                "view-fullscreen-symbolic",
                "Book View (F11)",
                Msg::Book,
            ));
        }
        bar = bar.push(
            button::icon(icon::from_name("view-more-symbolic"))
                .name("Reading options")
                .tooltip("Reading options")
                .selected(self.tools)
                .on_press(Msg::Tools),
        );
        widget::container(bar)
            .padding([6, if width < 440. { 6 } else { 12 }])
            .height(48)
            .into()
    }

    fn tools(&self, article: &FullArticle, narrow: bool) -> Element<'_, Msg> {
        let mut row = widget::Row::new()
            .align_y(Alignment::Center)
            .spacing(4)
            .push(action("zoom-out-symbolic", "Smaller text", Msg::Zoom(-5)))
            .push(
                button::text(format!("{}%", self.zoom))
                    .tooltip("Reset text size")
                    .padding([0, 6])
                    .on_press(Msg::Zoom(0)),
            )
            .push(action("zoom-in-symbolic", "Larger text", Msg::Zoom(5)))
            .push(widget::space().width(Length::Fill));
        if narrow {
            row = row.push(read_action(article));
        }
        if article.url.as_ref().is_some_and(|u| web_url(u)) {
            if narrow {
                row = row.push(action(
                    "web-browser-symbolic",
                    "Open original in browser",
                    Msg::Original,
                ));
            }
            row = row.push(action("edit-copy-symbolic", "Copy article link", Msg::Copy));
            if narrow {
                row = row.push(self.full_icon());
            }
        }
        widget::container(row).padding([4, 12]).height(44).into()
    }

    fn full_icon(&self) -> Element<'static, Msg> {
        let label = if self.loading {
            "Loading full article…"
        } else if self.showing_full {
            "Show feed text"
        } else {
            "Read full article"
        };
        button::icon(icon::from_name("text-x-generic-symbolic"))
            .name(label)
            .tooltip(label)
            .selected(self.showing_full)
            .on_press_maybe((!self.loading).then_some(Msg::FullText))
            .into()
    }

    fn full_button(&self) -> Element<'static, Msg> {
        let label = if self.loading {
            "Loading…"
        } else if self.showing_full {
            "Feed text"
        } else {
            "Full article"
        };
        button::text(label)
            .tooltip(if self.showing_full {
                "Show the original feed text"
            } else {
                "Load the full article from the publisher"
            })
            .on_press_maybe((!self.loading).then_some(Msg::FullText))
            .into()
    }

    fn scroll_view<'a>(
        &self,
        article: &'a FullArticle,
        story: &'a Story,
        available: f32,
        images: &Images,
    ) -> Element<'a, Msg> {
        let margin = margin(available);
        let width = (available - 2. * margin as f32).clamp(100., 720.);
        let typeface = Typeface::new(self.zoom, width);
        let header = widget::Column::new()
            .spacing(9)
            .push(
                text::heading(article.feed_name.as_str())
                    .class(theme::Text::Accent)
                    .wrapping(Wrapping::WordOrGlyph),
            )
            .push(typeface.paragraph(PageStyle::Heading(1), article.title.as_str(), &[]))
            .push(text::body(story.meta.as_str()).wrapping(Wrapping::WordOrGlyph));
        let mut body = widget::Column::new()
            .spacing(18)
            .max_width(720)
            .push(header);
        for block in story.doc.blocks.iter().skip(1) {
            if let Some((style, text, links)) = block.as_text() {
                body = body.push(typeface.paragraph(style, text, links));
            } else if let Block::Image { url, alt } = block
                && let Some(figure) = picture(images, url, alt, Length::Shrink)
            {
                body = body.push(figure);
            }
        }
        if article.url.as_ref().is_some_and(|u| web_url(u)) {
            body = body.push(
                widget::Row::new()
                    .align_y(Alignment::Center)
                    .spacing(8)
                    .push(self.full_button())
                    .push(
                        button::text("Open original")
                            .trailing_icon(crate::symbols::symbol("external-link-symbolic"))
                            .on_press(Msg::Original),
                    ),
            );
        }
        let scroll = widget::scrollable(
            widget::container(body)
                .padding([18, margin])
                .center_x(Length::Fill),
        )
        .id("article")
        .name(article.title.as_str())
        .height(Length::Fill)
        .on_scroll(|viewport| Msg::Progress(viewport.relative_offset().y));
        widget::Column::new()
            .push(
                widget::determinate_linear(self.progress)
                    .girth(2)
                    .width(Length::Fill),
            )
            .push(scroll)
            .into()
    }
}

fn action(name: &'static str, label: &'static str, msg: Msg) -> Element<'static, Msg> {
    button::icon(icon::from_name(name))
        .name(label)
        .tooltip(label)
        .on_press(msg)
        .into()
}

fn read_action(article: &FullArticle) -> Element<'static, Msg> {
    if article.is_read {
        action("mail-read-symbolic", "Mark unread", Msg::Read)
    } else {
        action("mail-unread-symbolic", "Mark read", Msg::Read)
    }
}

fn margin(width: f32) -> u16 {
    if width < 440. {
        16
    } else if width < 660. {
        26
    } else {
        38
    }
}

fn picture(images: &Images, url: &str, alt: &str, height: Length) -> Option<Element<'static, Msg>> {
    if let Some(handle) = images.get(url) {
        Some(
            widget::image(handle.clone())
                .name(alt.to_owned())
                .width(Length::Fill)
                .height(height)
                .content_fit(ContentFit::Contain)
                .border_radius(12.)
                .into(),
        )
    } else if alt.trim().is_empty() && height == Length::Shrink {
        None
    } else {
        let label = if alt.trim().is_empty() {
            "Image unavailable".to_owned()
        } else {
            alt.chars().take(160).collect()
        };
        Some(
            widget::container(text::caption(label).wrapping(Wrapping::WordOrGlyph))
                .center_x(Length::Fill)
                .center_y(height)
                .into(),
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Typeface {
    zoom: u16,
    narrow: bool,
    body: Font,
    mono: Font,
    bold: Font,
}

impl Typeface {
    fn new(zoom: u16, width: f32) -> Self {
        Self {
            zoom,
            narrow: width < 430.,
            body: font::default(),
            mono: font::mono(),
            bold: font::bold(),
        }
    }

    // Both pagination and rendering use these values, including line height.
    fn metrics(self, style: PageStyle) -> (Font, f32, f32) {
        let (font, size, leading) = match style {
            // Give the last line's descenders room inside the heading's
            // redraw bounds, including at fractional display scales.
            PageStyle::Heading(1) => (self.bold, if self.narrow { 24. } else { 30. }, 1.32),
            PageStyle::Heading(2) => (self.bold, 22., 1.28),
            PageStyle::Heading(_) => (self.bold, 20., 1.3),
            PageStyle::Code => (self.mono, 15., 1.45),
            PageStyle::Quote => (
                Font {
                    style: cosmic::iced::font::Style::Italic,
                    ..self.body
                },
                18.,
                1.5,
            ),
            _ => (self.body, if self.narrow { 17. } else { 18. }, 1.52),
        };
        (font, size * self.zoom as f32 / 100., leading)
    }

    fn paragraph<'a>(
        self,
        style: PageStyle,
        value: impl Into<Cow<'a, str>>,
        links: &[Link],
    ) -> Element<'a, Msg> {
        let (font, size, leading) = self.metrics(style);
        let value = value.into();
        if links.is_empty() {
            let paragraph = widget::selectable_text(value)
                .size(size)
                .line_height(leading)
                .font(font)
                .shaping(Shaping::Advanced)
                .wrapping(Wrapping::WordOrGlyph)
                .width(Length::Fill);
            return if matches!(style, PageStyle::Heading(_)) {
                widget::container(paragraph).clip(true).into()
            } else {
                paragraph.into()
            };
        }
        let mut spans: Vec<Span<'_, String>> = Vec::with_capacity(links.len() * 2 + 1);
        let accent: cosmic::iced::Color = theme::active().cosmic().accent_text_color().into();
        let fragment = |range: std::ops::Range<usize>| match &value {
            Cow::Borrowed(s) => {
                let source: &'a str = s;
                Cow::Borrowed(&source[range])
            }
            Cow::Owned(s) => Cow::Owned(s[range].to_owned()),
        };
        let mut start = 0;
        for link in links {
            if link.start < start
                || link.text.is_empty()
                || !value
                    .get(link.start..)
                    .is_some_and(|tail| tail.starts_with(&link.text))
                || !web_url(&link.url)
            {
                continue;
            }
            if link.start > start {
                spans.push(span(fragment(start..link.start)));
            }
            let end = link.start + link.text.len();
            spans.push(
                span(fragment(link.start..end))
                    .link(link.url.clone())
                    .color(accent)
                    .underline(true),
            );
            start = end;
        }
        if start < value.len() {
            spans.push(span(fragment(start..value.len())));
        }
        rich_text(spans)
            .on_link_click(Msg::Link)
            .size(size)
            .font(font)
            .line_height(leading)
            .width(Length::Fill)
            .wrapping(Wrapping::WordOrGlyph)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn article() -> FullArticle {
        FullArticle {
            stable_id: "sample".into(),
            feed_stable_id: "digest".into(),
            feed_name: "Digest".into(),
            title: "A sample".into(),
            url: Some("https://example.org/story".into()),
            summary: Some(
                "<h1>A  sample</h1><p>Feed summary.</p><img src='/lead.jpg' alt='An illustration'>"
                    .into(),
            ),
            image_url: Some("https://example.org/lead.jpg".into()),
            published_at: None,
            updated_at: None,
            inserted_at: 0,
            content: None,
            provider_id: None,
            author: None,
            image_source: None,
            enclosure_url: None,
            enclosure_type: None,
            is_read: true,
            is_starred: false,
        }
    }

    #[test]
    fn header_and_lead_image_appear_once_with_their_text() {
        let mut pane = Reading::default();
        pane.open(article());
        let blocks = &pane.story().unwrap().doc.blocks;
        assert_eq!(blocks.len(), 3);
        assert!(matches!(&blocks[0], Block::Heading { level: 1, text } if text == "A sample"));
        assert!(matches!(&blocks[1], Block::Image { alt, .. } if alt == "An illustration"));
        assert!(matches!(&blocks[2], Block::Paragraph { text, .. } if text == "Feed summary."));
        assert_eq!(pane.image_urls(), ["https://example.org/lead.jpg"]);
    }

    #[test]
    fn extraction_is_retryable_scoped_and_reversible() {
        let mut pane = Reading::default();
        pane.open(article());
        assert!(matches!(pane.update(Msg::FullText), Effect::Extract { .. }));
        assert_eq!(pane.update(Msg::FullText), Effect::None);
        assert!(!pane.extracted("old", Err("old failure".into())));
        assert!(pane.loading && pane.failed.is_none());
        assert!(!pane.extracted("sample", Err("offline".into())));
        assert!(!pane.loading && !pane.showing_full && pane.failed.is_some());
        assert!(matches!(pane.update(Msg::FullText), Effect::Extract { .. }));
        assert!(pane.extracted(
            "sample",
            Ok(Document {
                blocks: vec![Block::Quote("Full text".into())]
            })
        ));
        assert!(pane.showing_full && pane.failed.is_none());
        assert_eq!(pane.update(Msg::FullText), Effect::DocumentChanged);
        assert!(!pane.showing_full);
        assert_eq!(pane.update(Msg::FullText), Effect::DocumentChanged);
        assert!(pane.showing_full);
        pane.update(Msg::Progress(0.42));
        let mut updated = article();
        updated.is_starred = true;
        assert_eq!(pane.open(updated.clone()), Some(0.42));
        assert!(pane.showing_full);
        assert!(pane.article.as_ref().unwrap().is_starred);
        updated.content = Some("<p>Updated story</p>".into());
        assert_eq!(pane.open(updated), None);
        assert!(!pane.extracted("sample", Err("old failure".into())));
        assert!(pane.failed.is_none());
        assert!(pane.full.is_none() && !pane.showing_full);
    }

    #[test]
    fn mode_switches_do_not_fetch_or_reset_the_current_scroll() {
        let mut pane = Reading::default();
        pane.open(article());
        pane.update(Msg::Progress(0.74));
        assert_eq!(pane.scroll_progress(), Some(0.74));
        pane.update(Msg::Zoom(5));
        assert_eq!(pane.scroll_progress(), Some(0.74));
        assert_eq!(pane.update(Msg::Pages), Effect::None);
        assert_eq!(pane.scroll_progress(), None);
        pane.update(Msg::Progress(0.));
        assert_eq!(pane.update(Msg::Scroll), Effect::ScrollTo(0.74));
        pane.update(Msg::Progress(f32::NAN));
        assert_eq!(pane.update(Msg::Book), Effect::Fullscreen(true));
        assert_eq!(pane.update(Msg::Back), Effect::Fullscreen(false));
        assert_eq!(pane.update(Msg::Scroll), Effect::ScrollTo(0.74));
        assert!(!pane.loading);
    }

    #[test]
    fn resume_keeps_the_feed_and_extracted_document_separate() {
        let mut pane = Reading::default();
        pane.open(article());
        let feed = ReadingPosition {
            progress: 0.4,
            ..Default::default()
        };
        let full = ReadingPosition {
            paged: true,
            anchor: Some(625),
            progress: 0.7,
        };
        pane.resume(Some(feed), Some(full));
        assert_eq!(pane.position(), (false, feed));
        assert!(pane.full.is_none() && !pane.loading);
        pane.update(Msg::FullText);
        assert!(pane.extracted(
            "sample",
            Ok(Document {
                blocks: vec![Block::Quote("Full text".into())]
            })
        ));
        assert_eq!(pane.position().1.anchor, full.anchor);
        assert!(pane.paged && !pane.book);
        pane.update(Msg::FullText);
        assert_eq!(pane.position(), (false, feed));
        pane.update(Msg::Pages);
        assert_eq!(pane.position().1.anchor, None);
        assert_eq!(pane.position().1.progress, 0.4);
    }

    #[test]
    fn only_web_links_can_leave_reader() {
        let mut pane = Reading::default();
        pane.open(article());
        for target in [
            "file:///tmp/x",
            "javascript:alert(1)",
            "data:,x",
            "/local",
            "https://name@example.com/",
        ] {
            assert_eq!(pane.update(Msg::Link(target.into())), Effect::None);
        }
        assert_eq!(
            pane.update(Msg::Original),
            Effect::Open("https://example.org/story".into())
        );
        assert_eq!(
            pane.update(Msg::Link("http://example.org/".into())),
            Effect::Open("http://example.org/".into())
        );
    }

    #[test]
    fn zoom_persists_across_stories_and_esc_exits_book() {
        let mut pane = Reading::default();
        pane.open(article());
        assert_eq!(pane.update(Msg::Zoom(-80)), Effect::SaveZoom(80));
        assert_eq!(pane.update(Msg::Zoom(99)), Effect::SaveZoom(160));
        pane.clear();
        pane.open(article());
        assert_eq!(pane.zoom, 160);
        assert_eq!(pane.update(Msg::Zoom(0)), Effect::SaveZoom(100));
        assert_eq!(pane.update(Msg::Book), Effect::Fullscreen(true));
        let mut next = article();
        next.stable_id = "next".into();
        pane.open(next);
        assert!(pane.book && pane.paged);
        assert_eq!(pane.update(Msg::Back), Effect::Fullscreen(false));
        assert_eq!(pane.update(Msg::Back), Effect::Back);
    }
}
