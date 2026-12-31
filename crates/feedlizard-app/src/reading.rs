// SPDX-License-Identifier: MPL-2.0
//! The article pane owns presentation state. The application handles storage,
//! network, clipboard and window operations in response to `Effect`.
mod contents;
mod find;
mod pages;
mod photo;
mod scroll;
mod style;
mod turn;
mod up_next;
pub(crate) use style::serif_font;
pub use style::{Density, PageTurn, ReaderStyle};
pub use up_next::UpNext;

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
    Photo(photo::Photo),
    SaveImage,
    Pan(cosmic::iced::Vector, Size),
    Follow {
        from: String,
        target: Option<String>,
    },
    Read,
    Star,
    Later,
    Copy,
    Original,
    Link(String),
    FullText,
    Tools,
    FocusMode,
    GrabPage(widget::Id, bool, f32),
    ReleasePage(widget::Id, Option<(f32, bool)>),
    TurnFinished(widget::Id),
    PagePreview,
    PreviewAt(u32),
    PreviewDigit(Option<u8>),
    PreviewEdge(bool),
    AcceptPage,
    UndoJump(widget::Id),
    ExpireJump(widget::Id),
    Contents,
    Find,
    FindText(String),
    FindReady(String),
    FindFocus(bool),
    FindStep(bool),
    Jump(usize),
    Preferences,
    Scroll,
    Pages,
    Book,
    Zoom(i16),
    Previous,
    Next,
    Up,
    Down,
    Viewport(scroll::Session, cosmic::iced::widget::scrollable::Viewport),
    Progress(scroll::Session, f32),
    Wheel(cosmic::iced::mouse::ScrollDelta),
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    None,
    Back,
    Read,
    Star,
    Later,
    Copy(String),
    Open(String),
    Extract { id: String, url: String },
    Fullscreen(bool),
    DocumentChanged,
    ScrollBy(f32),
    ScrollTo(f32),
    RevealSection(usize),
    FocusFind,
    WaitForFind(String),
    OfferJumpUndo(widget::Id),
    LocateHeading,
    SaveZoom(u16),
    Preferences,
}

pub struct Reading {
    pub article: Option<FullArticle>,
    pub book: bool,
    photo: Option<photo::Photo>,
    pub focus_mode: bool,
    hidden: bool,
    last_active: std::time::Instant,
    pub zoom: u16,
    pub style: ReaderStyle,
    pub reduced_motion: bool,
    // The available width also depends on whether the sidebar is visible.
    pub compact: Cell<bool>,
    feed: Option<Story>,
    full: Option<Story>,
    showing_full: bool,
    alternate: Option<ReadingPosition>,
    loading: bool,
    failed: Option<String>,
    tools: bool,
    contents: Option<usize>,
    find: Option<find::Search>,
    scroll_width: Cell<f32>,
    paged: bool,
    progress: f32,
    scroll_height: Cell<f32>,
    scroll: scroll::Tracker,
    pages: RefCell<pages::Layout>,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            article: None,
            book: false,
            photo: None,
            focus_mode: false,
            hidden: false,
            last_active: std::time::Instant::now(),
            zoom: 100,
            style: ReaderStyle::default(),
            reduced_motion: false,
            compact: Cell::new(false),
            feed: None,
            full: None,
            showing_full: false,
            alternate: None,
            loading: false,
            failed: None,
            tools: false,
            contents: None,
            find: None,
            scroll_width: Cell::new(720.),
            paged: false,
            progress: 0.,
            scroll_height: Cell::new(480.),
            scroll: scroll::Tracker::default(),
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
    sections: Vec<contents::Section>,
    words: usize,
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
                text: headline(&article.title),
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
            sections: pages::sections(&doc),
            words,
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
            current.later_id = article.later_id;
            if *current == article {
                return Some(self.progress);
            }
        }
        let content = article.content.as_deref().filter(|s| !s.trim().is_empty());
        let source = content.or(article.summary.as_deref()).unwrap_or("");
        // Old imports saved only a flattened preview. Leave markup and
        // explicit paragraph breaks intact on entries that still have them.
        let preview;
        let flat = content.is_none() && !source.contains(['<', '\n', '\r']);
        let source = if flat {
            preview = clean_preview(source);
            preview.as_str()
        } else {
            source
        };
        let base = article.url.as_deref().filter(|u| web_url(u));
        let mut doc = feedlizard_reader::parse_feed_html(source, base)
            .unwrap_or_else(|_| Document { blocks: vec![] });
        if flat
            && let [Block::Paragraph { text, links }] = doc.blocks.as_mut_slice()
            && links.is_empty()
        {
            space_flat_summary(text);
        }
        // Changing stories from a keyboard shortcut must not detach the
        // reader from a fullscreen window whose title bar is still hidden.
        *self = Self {
            zoom: self.zoom,
            style: self.style,
            reduced_motion: self.reduced_motion,
            book: self.book,
            focus_mode: self.book && self.focus_mode,
            paged: self.book || self.paged,
            ..Self::default()
        };
        self.feed = Some(Story::new(&article, doc));
        self.article = Some(article);
        None
    }

    pub fn clear(&mut self) {
        *self = Self {
            zoom: self.zoom,
            style: self.style,
            reduced_motion: self.reduced_motion,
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
                    self.scroll.saved_anchor()
                },
            },
        )
    }

    pub fn resume(&mut self, feed: Option<ReadingPosition>, full: Option<ReadingPosition>) {
        self.alternate = full;
        self.restore_position(feed);
    }

    pub fn saved_source(&self, id: &str) -> Option<Document> {
        self.article.as_ref().filter(|a| a.stable_id == id)?;
        self.full.as_ref().map(|story| story.doc.clone())
    }

    /// Return true if the reader switched documents. A background download
    /// can finish while a manual request for the same text is still pending.
    pub fn attach_cached(&mut self, doc: Document, prefer_full: bool) -> bool {
        let Some(article) = &self.article else {
            return false;
        };
        if doc.blocks.is_empty() || self.full.is_some() {
            return false;
        }
        self.full = Some(Story::new(article, doc));
        self.failed = None;
        let requested = std::mem::take(&mut self.loading);
        if (prefer_full || requested) && !self.showing_full {
            self.switch_document();
            return true;
        }
        false
    }

    fn restore_position(&mut self, saved: Option<ReadingPosition>) {
        let saved = saved.unwrap_or(ReadingPosition {
            paged: self.paged,
            ..Default::default()
        });
        self.paged = self.book || saved.paged;
        self.scroll = scroll::Tracker::default();
        self.progress = saved.progress;
        let pages = self.pages.get_mut();
        *pages = pages::Layout::default();
        if self.paged {
            // Forced Book View must not interpret a scroll bookmark as a byte offset.
            pages.restore(
                if saved.paged { saved.anchor } else { None },
                saved.progress,
            );
        } else {
            self.scroll.restore(saved.anchor);
        }
    }

    // Feed excerpts and extracted web pages are different documents. Keep
    // independent positions without re-fetching a site on startup.
    fn switch_document(&mut self) {
        self.contents = None;
        self.close_find();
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

    pub fn focus_activity(&mut self) {
        self.last_active = std::time::Instant::now();
        self.hidden = false;
    }
    pub fn idle(&mut self) {
        if self.focus_mode
            && self.book
            && self.last_active.elapsed().as_secs() >= 4
            && !self.tools
            && !self.finding()
            && !self.previewing()
            && self.contents.is_none()
        {
            self.hidden = true;
        }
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

    pub fn reflow(
        &self,
        session: &scroll::Session,
        view: cosmic::iced::widget::scrollable::Viewport,
    ) -> Option<cosmic::iced::Task<f32>> {
        self.scroll_progress()?;
        if !self.scroll.owns(session) {
            return None;
        }
        self.scroll.changed(view, || self.match_target())
    }

    fn enter_pages(&mut self) {
        let offset = self.story().and_then(|s| self.scroll.page_anchor(&s.doc));
        self.pages.get_mut().seek(self.progress, offset);
        self.paged = true;
    }

    pub fn photo_control(&mut self, back: Option<bool>) -> Option<widget::Id> {
        self.photo.as_mut().map(|p| p.focus_id(back))
    }
    pub fn image_to_save(&self) -> Option<photo::Photo> {
        self.photo.clone()
    }
    /// The article can remain visible after keyboard focus moves to the list.
    /// Dismiss transient navigation before its shortcuts stop being routed here.
    pub fn leave_reader(&mut self) {
        self.pages.get_mut().cancel_turn();
        self.pages.get_mut().clear_undo();
        self.close_find();
        if self.previewing() {
            self.pages.get_mut().end_preview(false);
            self.focus_activity();
        }
    }

    pub fn jump_undo_id(&self) -> Option<widget::Id> {
        self.pages.borrow().undo_id()
    }

    pub fn can_preview_pages(&self) -> bool {
        self.paged && self.pages.borrow().can_preview()
    }
    pub fn previewing(&self) -> bool {
        self.pages.borrow().previewing()
    }
    pub fn viewing_image(&self) -> bool {
        self.photo.is_some()
    }
    pub fn update(&mut self, msg: Msg) -> Effect {
        if matches!(msg, Msg::Back) && self.pages.get_mut().dragging() {
            self.pages.get_mut().cancel_turn();
            return Effect::None;
        }
        if let Msg::TurnFinished(id) = msg {
            self.pages.get_mut().finish_turn(&id);
            return Effect::None;
        }
        if let Msg::ExpireJump(id) = msg {
            self.pages.get_mut().finish_undo(&id, false);
            return Effect::None;
        }
        if matches!(
            msg,
            Msg::Book
                | Msg::Back
                | Msg::Scroll
                | Msg::Contents
                | Msg::Find
                | Msg::FullText
                | Msg::Photo(_)
        ) {
            self.pages.get_mut().clear_undo();
            self.pages.get_mut().cancel_turn();
        }
        if let Msg::Photo(image) = msg {
            self.photo = Some(image);
            self.focus_activity();
            return Effect::None;
        }
        if let Some(photo) = &mut self.photo {
            match msg {
                Msg::Zoom(z) => photo.adjust(z),
                Msg::Previous => photo.arrow(1., 0.),
                Msg::Next => photo.arrow(-1., 0.),
                Msg::Up => photo.arrow(0., 1.),
                Msg::Down => photo.arrow(0., -1.),
                Msg::Pan(delta, size) => photo.move_by(delta, size),
                Msg::Back => {
                    self.photo = None;
                    self.focus_activity();
                }
                _ => {}
            }
            return Effect::None;
        }
        if self.previewing() {
            match msg {
                Msg::PagePreview | Msg::Back | Msg::AcceptPage => {
                    let effect = self
                        .pages
                        .get_mut()
                        .end_preview(matches!(msg, Msg::AcceptPage));
                    self.focus_activity();
                    return effect;
                }
                Msg::Book
                | Msg::Pages
                | Msg::Scroll
                | Msg::Contents
                | Msg::Find
                | Msg::Tools
                | Msg::FullText => {
                    self.pages.get_mut().end_preview(false);
                }
                _ => {}
            }
        }
        if self.finding() {
            match msg {
                Msg::Back => {
                    self.close_find();
                    return Effect::None;
                }
                Msg::Book
                | Msg::Pages
                | Msg::Scroll
                | Msg::Contents
                | Msg::Tools
                | Msg::PagePreview => self.close_find(),
                _ => {}
            }
        }
        if let Some(index) = self.contents {
            match msg {
                Msg::Contents | Msg::Back => return self.dismiss_contents(),
                Msg::Jump(i) => return self.choose_section(i),
                Msg::Next | Msg::Down => return self.select_section(index.saturating_add(1)),
                Msg::Previous | Msg::Up => return self.select_section(index.saturating_sub(1)),
                Msg::Wheel(_) | Msg::Viewport(..) | Msg::Progress(..) | Msg::Tools => {
                    return Effect::None;
                }
                _ => {}
            }
        }
        let Some(article) = self.article.as_ref() else {
            return Effect::None;
        };
        let url = || article.url.as_ref().filter(|u| web_url(u));
        match msg {
            Msg::FocusMode => {
                self.focus_mode = !self.focus_mode;
                self.focus_activity();
                Effect::None
            }
            Msg::PagePreview if self.can_preview_pages() && self.contents.is_none() => {
                self.pages.get_mut().start_preview();
                if self.previewing() {
                    self.focus_activity();
                }
                Effect::None
            }
            Msg::UndoJump(id) if self.paged => {
                self.pages.get_mut().finish_undo(&id, true);
                self.focus_activity();
                Effect::None
            }
            Msg::PreviewDigit(digit) => {
                self.pages.get_mut().preview_digit(digit);
                Effect::None
            }
            Msg::PreviewAt(spread) => {
                self.pages.get_mut().preview_spread(spread as usize);
                Effect::None
            }
            Msg::PreviewEdge(last) => {
                self.pages.get_mut().preview_edge(last);
                Effect::None
            }
            Msg::Find => self.open_find(),
            Msg::FindText(query) => self.find_text(query),
            Msg::FindReady(query) => self.finish_find(&query),
            Msg::FindStep(forward) => self.find_step(forward),
            Msg::FindFocus(focused) => {
                if let Some(search) = &mut self.find {
                    search.focused = focused;
                }
                Effect::None
            }
            Msg::Contents => self.open_contents(),
            Msg::Back if !self.book => Effect::Back,
            Msg::Read => Effect::Read,
            Msg::Star => Effect::Star,
            Msg::Later => Effect::Later,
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
            Msg::Preferences => Effect::Preferences,
            Msg::Tools => {
                self.tools = !self.tools;
                Effect::None
            }
            Msg::Book | Msg::Back => {
                if !self.paged {
                    self.enter_pages();
                }
                self.book = !self.book;
                if !self.book {
                    self.focus_mode = false;
                }
                self.focus_activity();
                self.contents = None;
                self.tools = false;
                Effect::Fullscreen(self.book)
            }
            Msg::Scroll | Msg::Pages if !self.book => {
                self.contents = None;
                let paged = matches!(msg, Msg::Pages);
                if paged == self.paged {
                    return Effect::None;
                }
                if paged {
                    self.enter_pages();
                    Effect::None
                } else {
                    self.paged = false;
                    self.progress = self.pages.get_mut().position();
                    if let Some(offset) = self.pages.get_mut().turned_anchor()
                        && let Some(story) = self.story()
                    {
                        self.scroll = scroll::Tracker::from_page(&story.doc, offset);
                        return Effect::LocateHeading;
                    }
                    let original = self.scroll.saved_anchor();
                    self.scroll = scroll::Tracker::default();
                    self.scroll.restore(original);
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
            Msg::Progress(session, value)
                if self.scroll.owns(&session) && value.is_finite() && !self.book && !self.paged =>
            {
                self.progress = value.clamp(0., 1.);
                Effect::None
            }
            Msg::GrabPage(id, forward, corner) if self.paged && self.contents.is_none() => {
                self.pages.get_mut().grab(id, forward, corner);
                Effect::None
            }
            Msg::ReleasePage(id, progress) => {
                self.pages.get_mut().release(&id, progress);
                Effect::None
            }
            Msg::Wheel(delta) if self.book || self.paged => {
                self.pages.get_mut().wheel(delta);
                Effect::None
            }
            _ => Effect::None,
        }
    }

    pub fn view<'a>(
        &'a self,
        compact: bool,
        size: Size,
        images: &'a Images,
        next: Option<UpNext<'a>>,
    ) -> Element<'a, Msg> {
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
        let hide =
            self.book && self.focus_mode && self.hidden && !self.tools && self.contents.is_none();
        let bar = if let Some(search) = &self.find {
            search.bar(size.width)
        } else if hide {
            widget::space().height(48).into()
        } else {
            self.toolbar(article, compact, size.width)
        };
        // Keep the article in the same widget-tree slot when opening the
        // tools or showing a failed extraction, preserving the live scroll.
        let mut controls = widget::Column::new().push(bar);
        // Keep pagination stable when the controls fade away.
        let mut height = size.height - 48.;
        if self.tools {
            controls = controls.push(self.tools(article, size.width));
            height -= if size.width < 406. { 80. } else { 44. };
        }
        if self.contents.is_none()
            && size.width < 680.
            && let Some(percent) = self.resume_full_percent()
        {
            controls = controls.push(
                widget::container(
                    button::standard(format!("Resume full article · {percent}%"))
                        .tooltip("Load from the publisher and return to your place")
                        .on_press(Msg::FullText),
                )
                .center_x(Length::Fill)
                .height(44),
            );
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
            self.page_view(article, story, Size::new(size.width, height), images, next)
        } else if let Some(index) = self.contents {
            self.contents_view(story, index, None)
        } else {
            self.scroll_height.set(height.max(80.));
            self.scroll_view(article, story, size.width, images, next)
        };
        let base = widget::container(widget::Column::new().push(controls).push(content))
            .class(if self.book {
                theme::Container::Background
            } else {
                theme::Container::Primary
            })
            .width(Length::Fill)
            .height(Length::Fill);
        let mut surface = cosmic::iced::widget::Stack::new().push(base);
        if let Some(photo) = &self.photo {
            surface = surface.push(photo.view(size.width));
        }
        surface.into()
    }

    fn toolbar(&self, article: &FullArticle, compact: bool, width: f32) -> Element<'_, Msg> {
        let mut bar = widget::Row::new()
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .spacing(4);
        if self.contents.is_some() {
            return widget::container(
                button::text("Back to article")
                    .leading_icon(icon::from_name("go-previous-symbolic"))
                    .tooltip("Return to your place (Esc)")
                    .on_press(Msg::Back),
            )
            .padding([6, 12])
            .height(48)
            .into();
        }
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
            if width > 760. {
                bar = bar.push(
                    button::text(if self.focus_mode {
                        "Exit Focus"
                    } else {
                        "Focus"
                    })
                    .tooltip("Hide controls after four seconds · F10")
                    .on_press(Msg::FocusMode),
                );
            }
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
        if self.has_contents() && width >= 500. {
            bar = bar.push(self.contents_button(width >= 780.));
        }
        if width >= 740. {
            bar = bar.push(find_action());
        }
        bar = bar.push(widget::space().width(Length::Fill));
        let has_url = article.url.as_ref().is_some_and(|u| web_url(u));
        if has_url {
            if width >= 680.
                && let Some(percent) = self.resume_full_percent()
            {
                bar = bar.push(
                    button::text(format!("Resume full article · {percent}%"))
                        .tooltip("Load from the publisher and return to your place")
                        .on_press(Msg::FullText),
                );
            } else if self.resume_full_percent().is_none() {
                if width >= 580. {
                    bar = bar.push(self.full_button());
                } else if width >= 440. {
                    bar = bar.push(self.full_icon());
                }
            }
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
        let saved = article.later_id.is_some();
        let label = if saved {
            "Remove from Read Later (L)"
        } else {
            "Save to Read Later (L)"
        };
        bar = bar.push(
            button::icon(crate::symbols::symbol(if saved {
                "saved-symbolic"
            } else {
                "later-symbolic"
            }))
            .name(label)
            .tooltip(label)
            .selected(saved)
            .on_press(Msg::Later),
        );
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

    fn tools(&self, article: &FullArticle, width: f32) -> Element<'_, Msg> {
        let narrow = width < 440.;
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
            .push(
                button::text("Aa")
                    .padding([0, 6])
                    .tooltip("Font, paper and spacing")
                    .on_press(Msg::Preferences),
            )
            .push(widget::space().width(Length::Fill));
        if (406.0..740.).contains(&width) {
            row = row.push(find_action());
        }
        if self.has_contents() && (406.0..500.).contains(&width) {
            row = row.push(self.contents_button(false));
        }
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
            if narrow && self.resume_full_percent().is_none() {
                row = row.push(self.full_icon());
            }
        }
        if width < 406. {
            let mut extra = widget::Row::new().align_y(Alignment::Center).push(
                button::text("Find")
                    .leading_icon(icon::from_name("system-search-symbolic"))
                    .tooltip("Find in article (Ctrl+F)")
                    .on_press(Msg::Find),
            );
            if self.has_contents() {
                extra = extra.push(self.contents_button(true));
            }
            return widget::container(widget::Column::new().push(row).push(extra))
                .padding([4, 6])
                .height(80)
                .into();
        }
        widget::container(row).padding([4, 12]).height(44).into()
    }

    fn resume_full_percent(&self) -> Option<u8> {
        if self.showing_full
            || self.full.is_some()
            || self.loading
            || self.failed.is_some()
            || !self.article.as_ref()?.url.as_deref().is_some_and(web_url)
        {
            return None;
        }
        self.alternate
            .filter(|p| p.progress > 0. && p.progress < 1.)
            .map(|p| feedlizard_storage::ResumePoint::new(p.progress, true).percent)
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
            } else if self.full.is_some() {
                "Show full article"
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
        next: Option<UpNext<'a>>,
    ) -> Element<'a, Msg> {
        let margin = self.style.margin(available);
        let width = (available - 2. * margin as f32).clamp(100., self.style.max_width());
        let typeface = Typeface::new(self.zoom, width, self.style);
        self.scroll_width.set(width);
        let mut marks = self.marks(0);
        let header = widget::Column::new()
            .spacing(9)
            .push(
                text::heading(article.feed_name.as_str())
                    .class(theme::Text::Color(self.style.link()))
                    .wrapping(Wrapping::WordOrGlyph),
            )
            .push(
                typeface.paragraph(
                    PageStyle::Heading(1),
                    story.doc.blocks[0]
                        .as_text()
                        .map_or(article.title.as_str(), |(_, title, _)| title),
                    &[],
                    &mut marks,
                ),
            )
            .push(text::body(story.meta.as_str()).wrapping(Wrapping::WordOrGlyph));
        let mut body = widget::Column::new()
            .spacing(18)
            .max_width(self.style.max_width())
            .push(widget::container(header).id(scroll::block_id(0)));
        let mut table = None;
        for (index, block) in story.doc.blocks.iter().enumerate().skip(1) {
            if let Some((style @ PageStyle::TableRow { .. }, value, links)) = block.as_text() {
                let rows = table.take().unwrap_or_else(widget::Column::new);
                table = Some(
                    rows.push(
                        widget::container(typeface.paragraph(style, value, links, &mut marks))
                            .id(scroll::block_id(index)),
                    ),
                );
                continue;
            }
            if let Some(rows) = table.take() {
                body = body.push(rows);
            }
            if let Some((style, text, links)) = block.as_text() {
                body = body.push(
                    widget::container(typeface.paragraph(style, text, links, &mut marks))
                        .id(scroll::block_id(index)),
                );
            } else if let Block::Image { url, alt } = block {
                marks.image();
                if let Some(figure) = picture(images, url, alt, Length::Shrink) {
                    body = body.push(widget::container(figure).id(scroll::block_id(index)));
                }
            }
        }
        if let Some(rows) = table {
            body = body.push(rows);
        }
        body = body.push(
            widget::container(up_next::finished_reading(self.style.link())).center_x(Length::Fill),
        );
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
        if let Some(next) = next {
            body = body.push(next.card(article, self.style));
        }
        let session = self.scroll.session();
        let scroll = widget::scrollable(
            widget::container(body)
                .padding([18, margin])
                .center_x(Length::Fill),
        )
        .id("article")
        .name(article.title.as_str())
        .height(Length::Fill)
        .on_scroll(move |view| Msg::Viewport(session.clone(), view));
        widget::Column::new()
            .push(reading_progress(self.progress))
            .push(cosmic::iced::widget::themer(
                self.style.page_theme(),
                widget::container(scroll)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .class(self.style.paper()),
            ))
            .into()
    }
}

// Old summary-only imports have lost all their markup. Add breathing room
// inside the same block so scroll anchors, page offsets and phrase search
// still work. The stored text and the publisher's formatted copy never change.
fn space_flat_summary(text: &mut String) {
    use unicode_segmentation::UnicodeSegmentation;

    let mut remaining = text.chars().count();
    if remaining < 700 {
        return;
    }
    let mut spaced = String::new();
    let mut start = 0;
    let mut end = 0;
    let mut run = 0;
    for sentence in text.split_sentence_bounds() {
        let chars = sentence.chars().count();
        remaining -= chars;
        if remaining < 160 {
            break;
        }
        run += chars;
        end += sentence.len();
        if run < 300 || !sentence.ends_with(' ') {
            continue;
        }
        // A name or an abbreviation such as Dr. or U.S. can precede a capital.
        if let Some(word) = sentence
            .split_whitespace()
            .next_back()
            .and_then(|s| s.strip_suffix('.'))
            && (word.chars().count() <= 3 || word.contains('.'))
        {
            continue;
        }
        spaced.push_str(text[start..end].trim_end());
        spaced.push_str("\n\n");
        start = end;
        run = 0;
    }
    if start > 0 {
        spaced.push_str(&text[start..]);
        *text = spaced;
    }
}

// Keep a short final word with its neighbor. Never change the stored title,
// URLs, or the text used to generate search results and accessible names.
pub fn headline(title: &str) -> String {
    let Some((start, last)) = title.rsplit_once(' ') else {
        return title.to_owned();
    };
    if !last.is_empty()
        && last.chars().count() <= 10
        && let Some(prev) = start.split_whitespace().next_back()
        && prev.chars().count() + last.chars().count() <= 17
        && start != prev
        && !start.ends_with(char::is_whitespace)
    {
        return format!("{start}\u{a0}{last}");
    }
    title.to_owned()
}

pub fn clean_preview(snippet: &str) -> String {
    let mut clean = String::with_capacity(snippet.len());
    for word in snippet.split_whitespace() {
        let punctuation = word
            .chars()
            .all(|c| matches!(c, ',' | '.' | ')' | ']' | '!' | '?' | '…'));
        if !clean.is_empty() && !punctuation && !clean.ends_with(['(', '[', '“']) {
            clean.push(' ');
        }
        clean.push_str(word);
    }
    clean
}

// Match the position immediately. Animating this two-pixel strip used
// to keep repainting the window after the page or scroll had settled,
// even with reduced motion enabled.
fn reading_progress(value: f32) -> Element<'static, Msg> {
    cosmic::iced::widget::ProgressBar::new(0.0..=1., value)
        .girth(2)
        .into()
}

pub fn find_id() -> widget::Id {
    widget::Id::new("find-in-article")
}

fn find_action() -> Element<'static, Msg> {
    action(
        "system-search-symbolic",
        "Find in article (Ctrl+F)",
        Msg::Find,
    )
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

fn picture(images: &Images, url: &str, alt: &str, height: Length) -> Option<Element<'static, Msg>> {
    if let Some(handle) = images.get(url) {
        let name = if alt.is_empty() { "Article image" } else { alt }.to_owned();
        Some(
            button::custom(
                widget::image(handle.clone())
                    .name(name.clone())
                    .width(Length::Fill)
                    .height(height)
                    .content_fit(ContentFit::Contain)
                    .border_radius(12.),
            )
            .name(format!("Enlarge image · {name}"))
            .padding(0)
            .width(Length::Fill)
            .height(height)
            .class(theme::Button::ListItem([12.; 4]))
            .on_press(Msg::Photo(photo::Photo::new(
                handle.clone(),
                name,
                url.to_owned(),
            )))
            .into(),
        )
    } else if alt.trim().is_empty() {
        None
    } else {
        let label: String = alt.chars().take(160).collect();
        let caption = text::caption(label)
            .center()
            .wrapping(Wrapping::WordOrGlyph);
        Some(
            widget::container(caption)
                .center_x(Length::Fill)
                .center_y(height)
                .into(),
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Typeface {
    style: ReaderStyle,
    zoom: u16,
    narrow: bool,
    body: Font,
    mono: Font,
    bold: Font,
}

impl Typeface {
    fn new(zoom: u16, width: f32, style: ReaderStyle) -> Self {
        Self {
            style,
            zoom,
            narrow: width < 430.,
            body: if style.serif {
                style::serif_font()
            } else {
                font::default()
            },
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
            PageStyle::TableRow { header, .. } => (
                if header { self.bold } else { self.body },
                if self.narrow { 14. } else { 16. },
                1.4,
            ),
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
        let leading = match (style, self.style.spacing) {
            (PageStyle::Heading(_) | PageStyle::Code, _) => leading,
            (_, Density::Compact) => 1.35,
            (_, Density::Regular) => leading,
            (_, Density::Relaxed) => 1.78,
        };
        (font, size * self.zoom as f32 / 100., leading)
    }

    fn insets(style: PageStyle) -> (u16, u16) {
        match style {
            PageStyle::Code => (14, 12),
            PageStyle::Quote => (18, 4),
            PageStyle::TableRow { .. } => (9, 6),
            _ => (0, 0),
        }
    }

    fn paragraph<'a>(
        self,
        style: PageStyle,
        value: impl Into<Cow<'a, str>>,
        links: &[Link],
        marks: &mut find::Marks<'_>,
    ) -> Element<'a, Msg> {
        let (x, y) = Self::insets(style);
        if x == 0 {
            return self.inline(style, value, links, marks);
        }
        let tint = |alpha: f32| {
            let color = cosmic::iced::Color {
                a: alpha,
                ..self.style.link()
            };
            theme::Container::custom(move |_| cosmic::iced::widget::container::Style {
                background: Some(color.into()),
                border: cosmic::iced::Border::default().rounded(if style == PageStyle::Code {
                    10.
                } else {
                    3.
                }),
                ..Default::default()
            })
        };
        if let PageStyle::TableRow { header, shaded } = style {
            let value = value.into();
            let mut row = widget::Row::new().width(Length::Fill);
            let mut start = 0;
            for cell in value.split('\t') {
                let end = start + cell.len();
                let cell_links = feedlizard_reader::clipped_links(&value, links, start, end);
                let text = self.inline(style, cell.to_owned(), &cell_links, marks);
                row = row.push(widget::container(text).padding([y, x]).width(Length::Fill));
                start = end + 1;
            }
            return widget::container(row)
                .class(tint(if header {
                    0.14
                } else if shaded {
                    0.045
                } else {
                    0.
                }))
                .into();
        }
        let body = widget::container(self.inline(style, value, links, marks))
            .padding([y, x])
            .width(Length::Fill);
        if style == PageStyle::Quote {
            let bar = widget::container(widget::space())
                .width(3)
                .height(Length::Fill)
                .class(tint(0.65));
            cosmic::iced::widget::Stack::new()
                .push(body)
                .push(bar)
                .into()
        } else {
            body.class(tint(0.07)).into()
        }
    }

    fn inline<'a>(
        self,
        style: PageStyle,
        value: impl Into<Cow<'a, str>>,
        links: &[Link],
        marks: &mut find::Marks<'_>,
    ) -> Element<'a, Msg> {
        let (font, size, leading) = self.metrics(style);
        let value = value.into();
        let matches = marks.take(&value);
        if links.is_empty() && matches.is_empty() {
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
        let accent = self.style.link();
        let fragment = |range: std::ops::Range<usize>| match &value {
            Cow::Borrowed(s) => {
                let source: &'a str = s;
                Cow::Borrowed(&source[range])
            }
            Cow::Owned(s) => Cow::Owned(s[range].to_owned()),
        };
        let mut pending = matches.as_slice();
        let mut push = |mut start: usize, end: usize, url: Option<&String>| {
            while start < end {
                let mark = pending.first();
                let stop = match mark {
                    Some(m) if start < m.start => end.min(m.start),
                    Some(m) => end.min(m.end),
                    None => end,
                };
                let mut part = span(fragment(start..stop));
                if let Some(url) = url {
                    part = part.link(url.clone()).color(accent).underline(true);
                }
                if let Some(m) = mark.filter(|m| start >= m.start) {
                    part = m.paint(part);
                    if stop == m.end {
                        pending = &pending[1..];
                    }
                }
                spans.push(part);
                start = stop;
            }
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
                push(start, link.start, None);
            }
            let end = link.start + link.text.len();
            push(link.start, end, Some(&link.url));
            start = end;
        }
        if start < value.len() {
            push(start, value.len(), None);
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

    #[test]
    fn headline_keeps_short_last_word_with_its_neighbor() {
        assert_eq!(
            headline("A better reading app"),
            "A better reading\u{a0}app"
        );
        for title in [
            "One",
            "Two words",
            "Launch the Supercalifragilistic Edition",
            "Launch the new  app",
        ] {
            assert_eq!(headline(title), title);
        }
    }

    pub(super) fn article() -> FullArticle {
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
            later_id: None,
        }
    }

    #[test]
    fn reduced_motion_survives_open_switch_and_clear_without_overwriting_the_style() {
        let mut reader = Reading {
            reduced_motion: true,
            ..Reading::default()
        };
        reader.style.turn = PageTurn::Realistic;
        reader.open(article());
        assert!(reader.reduced_motion);
        let mut next = article();
        next.stable_id = "another".into();
        reader.open(next);
        assert!(reader.reduced_motion);
        reader.clear();
        assert!(reader.reduced_motion);
        assert_eq!(reader.style.turn, PageTurn::Realistic);
    }

    #[test]
    fn find_wraps_restores_and_ignores_pending_queries_on_source_change() {
        let mut reader = Reading::default();
        let mut a = article();
        a.summary = Some("Rain , sun and rain .".into());
        a.image_url = None;
        reader.open(a);
        reader.update(Msg::Pages);
        reader.pages.get_mut().jump(8);
        let before = reader.position();
        assert_eq!(reader.update(Msg::Find), Effect::FocusFind);
        reader.update(Msg::FindText("sun".into()));
        reader.update(Msg::FindText("rain".into()));
        reader.update(Msg::FindReady("sun".into()));
        assert_eq!(reader.position(), before);
        reader.update(Msg::FindReady("rain".into()));
        let last = reader.pages.borrow().current_anchor();
        assert!(last > 8);
        reader.update(Msg::FindStep(true));
        assert_eq!(reader.pages.borrow().current_anchor(), 7);
        reader.update(Msg::FindStep(false));
        assert_eq!(reader.pages.borrow().current_anchor(), last);
        reader.update(Msg::FindText(String::new()));
        assert_eq!(reader.position(), before);
        reader.update(Msg::FindText("sun".into()));
        assert!(reader.attach_cached(
            Document {
                blocks: vec![Block::Code("sun".into())]
            },
            true
        ));
        assert!(!reader.finding());
        let original = reader.position();
        reader.update(Msg::FindReady("sun".into()));
        assert_eq!(reader.position(), original);
        reader.update(Msg::Find);
        reader.update(Msg::Back);
        assert!(!reader.finding());
        assert_eq!(reader.update(Msg::Back), Effect::Back);
    }

    #[test]
    fn long_flat_previews_gain_spacing_without_changing_the_source_or_offsets() {
        let summary = "At sunrise, Dr. Collins measured the sea at 12.7°C before heading back to the harbor. ".repeat(14);
        let mut a = article();
        a.image_url = None;
        a.summary = Some(summary.clone());
        let mut reader = Reading::default();
        reader.open(a.clone());
        let story = reader.story().unwrap();
        assert_eq!(story.doc.blocks.len(), 2);
        let (_, spaced, _) = story.doc.blocks[1].as_text().unwrap();
        assert!(spaced.contains("harbor.\n\nAt sunrise"));
        assert!(!spaced.contains("Dr.\n"));
        assert_eq!(spaced.replace("\n\n", " "), summary.trim());
        assert_eq!(pages::text_length(spaced), pages::text_length(&summary));
        assert_eq!(reader.article.as_ref().unwrap().summary, a.summary);

        for source in [summary.clone(), format!("<p>{summary}</p>")] {
            a.content = Some(source);
            reader.open(a.clone());
            assert_eq!(
                reader.story().unwrap().doc.blocks[1].as_text().unwrap().1,
                summary.trim()
            );
        }
        let mut unbroken = "字".repeat(1024);
        space_flat_summary(&mut unbroken);
        assert_eq!(unbroken, "字".repeat(1024));
    }

    #[test]
    fn pages_carry_over_to_fresh_stories_and_respect_saved_scroll_positions() {
        let mut pane = Reading::default();
        pane.open(article());
        pane.update(Msg::Pages);
        let mut next = article();
        next.stable_id = "second".into();
        pane.open(next);
        pane.resume(None, None);
        assert!(pane.paged && !pane.book);
        pane.open(article());
        pane.resume(
            Some(ReadingPosition {
                paged: false,
                progress: 0.38,
                anchor: None,
            }),
            None,
        );
        assert_eq!(pane.scroll_progress(), Some(0.38));
    }

    #[test]
    fn description_only_story_keeps_paragraphs_in_scroll_and_pages_after_refresh() {
        let mut library = feedlizard_storage::Library::open(":memory:").unwrap();
        let url = "https://news.example/feed";
        let rss = |body: &str| {
            format!(
                "<rss><channel><title>Daily</title><item><guid>show</guid><title>Review</title><link>https://news.example/story</link><description><![CDATA[{body}]]></description></item></channel></rss>"
            )
        };
        library
            .ingest_document(url, &rss("First Second Third"), 1)
            .unwrap();
        let id = library.search("First", 1).unwrap().pop().unwrap().stable_id;
        library.set_article_starred(&id, true, 2).unwrap();
        library.mark_article_read(&id, true, 2).unwrap();
        let mut reader = Reading::default();
        reader.open(library.full_article(&id).unwrap());
        let body = "First\n<br/>\n\n<br/>\n<div><iframe></iframe><em>Second</em></div>\n<br/>\nThird <a href='/year'>review.</a>";
        library.ingest_document(url, &rss(body), 3).unwrap();
        let article = library.full_article(&id).unwrap();
        assert!(article.is_read && article.is_starred);
        assert_eq!(
            article.summary.as_deref(),
            Some("First Second Third review.")
        );
        reader.open(article);
        let doc = &reader.story().unwrap().doc;
        let text: Vec<_> = doc.blocks.iter().map(|b| b.as_text().unwrap().1).collect();
        assert_eq!(text, ["Review", "First", "Second", "Third review."]);
        let pages = feedlizard_reader::paginate(doc, 500, 18, 50, |_, _| 25);
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].chunks.len(), 4);
        assert!(
            matches!(&pages[0].chunks[3], feedlizard_reader::PageChunk::Text { links, .. }
            if links[0].url == "https://news.example/year" && links[0].start == 6)
        );
    }

    #[test]
    fn atom_xhtml_sections_and_plain_json_text_reach_the_reader() {
        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:media="http://search.yahoo.com/mrss/">
            <title>Magazine</title><entry><id>abc</id><title>Article</title>
            <media:content url="https://example.org/podcast" medium="audio"/>
            <content type="xhtml">
              <div xmlns="http://www.w3.org/1999/xhtml"><p>First &amp; second.</p><h2>Part two</h2>
              <p><a href="/local">Read on</a></p></div>
            </content></entry></feed>"#;
        let json = r#"{"version":"https://jsonfeed.org/version/1.1","title":"Daily","items":[{"id":"1","title":"Examples","content_html":" ", "content_text":"Show <img src='https://example.org/a.png'> &amp; text.\n\nEnd."}]}"#;
        let mut library = feedlizard_storage::Library::open(":memory:").unwrap();
        let mut pane = Reading::default();
        for (feed, body, query) in [("atom", atom, "first"), ("json", json, "examples")] {
            library
                .ingest_document(&format!("https://example.org/{feed}"), body, 1)
                .unwrap();
            let id = library.search(query, 1).unwrap().pop().unwrap().stable_id;
            let mut entry = library.full_article(&id).unwrap();
            entry.url = Some("https://example.org/news".into());
            pane.open(entry);
            let story = pane.story().unwrap();
            let blocks = &story.doc.blocks;
            if feed == "atom" {
                assert_eq!(story.sections.len(), 2);
                assert_eq!(blocks[1].as_text().unwrap().1, "First & second.");
                assert_eq!(
                    blocks[3].as_text().unwrap().2[0].url,
                    "https://example.org/local"
                );
            } else {
                assert!(pane.image_urls().is_empty());
                assert_eq!(
                    blocks[1].as_text().unwrap().1,
                    "Show <img src='https://example.org/a.png'> &amp; text."
                );
                assert_eq!(blocks[2].as_text().unwrap().1, "End.");
            }
        }
    }

    #[test]
    fn outline_jumps_by_heading_and_round_trips_across_reading_modes() {
        let mut pane = Reading::default();
        let mut entry = article();
        entry.content =
            Some("<p>Intro</p><h2>First</h2><p>Text</p><h3>Second</h3><p>More</p>".into());
        pane.open(entry);
        let last = &pane.story().unwrap().sections[2];
        let (offset, block) = (last.offset, last.block);
        let old = pane.scroll.session();
        assert_eq!(pane.update(Msg::Contents), Effect::RevealSection(0));
        assert_eq!(pane.update(Msg::Down), Effect::RevealSection(1));
        assert_eq!(pane.update(Msg::Jump(99)), Effect::None);
        assert_eq!(pane.update(Msg::Jump(2)), Effect::LocateHeading);
        assert!(!pane.scroll.owns(&old));
        assert_eq!(pane.scroll.current_block(), block);
        pane.update(Msg::Pages);
        assert_eq!(pane.pages.borrow().current_anchor(), offset);
        assert_eq!(pane.update(Msg::Contents), Effect::RevealSection(2));
        pane.update(Msg::Jump(1));
        assert_eq!(pane.update(Msg::Scroll), Effect::LocateHeading);
        assert_eq!(
            pane.scroll.current_block(),
            pane.story().unwrap().sections[1].block
        );
        let anchor = pane.position().1.anchor;
        pane.update(Msg::Contents);
        pane.update(Msg::Down);
        pane.update(Msg::Back);
        assert_eq!(pane.position().1.anchor, anchor);
        pane.open(article());
        assert_eq!(pane.update(Msg::Contents), Effect::None);
        assert!(pane.selected_section().is_none());
    }

    #[test]
    fn saved_article_opens_offline_at_its_own_position() {
        let mut pane = Reading::default();
        pane.open(article());
        pane.resume(
            Some(ReadingPosition {
                progress: 0.2,
                ..Default::default()
            }),
            Some(ReadingPosition {
                progress: 0.6,
                ..Default::default()
            }),
        );
        pane.attach_cached(
            feedlizard_reader::parse_feed_html("<p>Saved copy</p>", None).unwrap(),
            true,
        );
        assert!(pane.showing_full && !pane.loading);
        assert_eq!(pane.scroll_progress(), Some(0.6));
        pane.update(Msg::FullText);
        assert_eq!(pane.scroll_progress(), Some(0.2));
        // Reopening the same bookmark must respect an explicit switch to feed text.
        assert_eq!(pane.open(article()), Some(0.2));
        assert!(!pane.attach_cached(
            feedlizard_reader::parse_feed_html("<p>Saved copy</p>", None).unwrap(),
            true,
        ));
        assert!(!pane.showing_full);
        pane.update(Msg::FullText);
        assert!(pane.showing_full && !pane.loading);
    }

    #[test]
    fn full_text_resumes_only_after_request_and_styles_survive_navigation() {
        let mut pane = Reading::default();
        let style = ReaderStyle::parse("serif sepia relaxed compact");
        pane.style = style;
        pane.open(article());
        pane.resume(
            None,
            Some(ReadingPosition {
                progress: 0.47,
                ..Default::default()
            }),
        );
        assert_eq!(pane.resume_full_percent(), Some(47));
        assert!(!pane.loading && !pane.showing_full);
        assert!(matches!(pane.update(Msg::FullText), Effect::Extract { .. }));
        assert_eq!(pane.resume_full_percent(), None);
        assert!(pane.extracted(
            "sample",
            Ok(feedlizard_reader::parse_feed_html("<p>Complete article</p>", None).unwrap())
        ));
        assert_eq!(pane.scroll_progress(), Some(0.47));
        pane.clear();
        assert_eq!(pane.style, style);
        assert_eq!(pane.resume_full_percent(), None);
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
        pane.update(Msg::Progress(pane.scroll.session(), 0.42));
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
        pane.update(Msg::Progress(pane.scroll.session(), 0.74));
        assert_eq!(pane.scroll_progress(), Some(0.74));
        pane.update(Msg::Zoom(5));
        assert_eq!(pane.scroll_progress(), Some(0.74));
        assert_eq!(pane.update(Msg::Pages), Effect::None);
        assert_eq!(pane.scroll_progress(), None);
        pane.update(Msg::Progress(pane.scroll.session(), 0.));
        assert_eq!(pane.update(Msg::Scroll), Effect::ScrollTo(0.74));
        pane.update(Msg::Progress(pane.scroll.session(), f32::NAN));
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
        assert_eq!(pane.position(), (true, full));
        assert!(pane.paged && !pane.book);
        pane.update(Msg::FullText);
        assert_eq!(pane.position(), (false, feed));
        pane.update(Msg::Pages);
        assert_eq!(pane.position().1.anchor, None);
        assert_eq!(pane.position().1.progress, 0.4);
    }

    #[test]
    fn late_progress_cannot_move_a_different_story() {
        let mut pane = Reading::default();
        pane.open(article());
        let pending = Msg::Progress(pane.scroll.session(), 0.8);
        let mut next = article();
        next.stable_id = "another".into();
        pane.open(next);
        pane.update(pending);
        assert_eq!(pane.scroll_progress(), Some(0.));
    }

    #[test]
    fn offline_copy_can_satisfy_an_in_flight_full_article_request() {
        let mut pane = Reading::default();
        pane.open(article());
        pane.resume(
            None,
            Some(ReadingPosition {
                progress: 0.55,
                ..Default::default()
            }),
        );
        assert!(matches!(pane.update(Msg::FullText), Effect::Extract { .. }));
        pane.attach_cached(
            feedlizard_reader::parse_feed_html("<p>Saved text</p>", None).unwrap(),
            false,
        );
        assert!(!pane.extracted("sample", Err("offline".into())));
        assert!(pane.showing_full && !pane.loading && pane.failed.is_none());
        assert_eq!(pane.scroll_progress(), Some(0.55));
    }

    #[test]
    fn book_view_does_not_read_a_scroll_bookmark_as_a_page_offset() {
        let mut pane = Reading::default();
        pane.open(article());
        pane.update(Msg::Book);
        pane.resume(
            Some(ReadingPosition {
                paged: false,
                progress: 0.35,
                anchor: Some(123456),
            }),
            None,
        );
        assert_eq!(pane.position().1.anchor, None);
        assert_eq!(pane.position().1.progress, 0.35);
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
    fn focus_mode_never_hides_tools_or_leaks_into_normal_book_view() {
        let mut pane = Reading::default();
        pane.open(article());
        pane.update(Msg::Book);
        pane.update(Msg::FocusMode);
        pane.last_active -= std::time::Duration::from_secs(5);
        pane.tools = true;
        pane.idle();
        assert!(!pane.hidden);
        pane.tools = false;
        pane.idle();
        assert!(pane.hidden);
        pane.focus_activity();
        assert!(!pane.hidden);
        pane.update(Msg::Back);
        assert!(!pane.book && !pane.focus_mode);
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
        pane.update(Msg::FocusMode);
        let mut next = article();
        next.stable_id = "next".into();
        pane.open(next);
        pane.resume(None, None);
        assert!(pane.book && pane.paged && pane.focus_mode);
        assert_eq!(pane.update(Msg::Back), Effect::Fullscreen(false));
        assert!(!pane.focus_mode);
        assert_eq!(pane.update(Msg::Back), Effect::Back);
    }
}
