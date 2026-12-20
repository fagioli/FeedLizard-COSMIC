// SPDX-License-Identifier: MPL-2.0
//! Size the pages with the same text renderer used by the article widgets.
//! A resize or a font change reflows from a stable text offset.
use super::*;
use cosmic::iced::{
    Rectangle,
    advanced::text::{self as shaping, Ellipsize, EllipsizeHeightLimit, Paragraph as _},
    alignment,
    mouse::{self, ScrollDelta},
    widget::{Stack, canvas},
};
use feedlizard_reader::{Page, PageChunk, paginate_with_images};
use std::time::{Duration, Instant};

const GAP: u16 = 15;
const GUTTER: u16 = 12;
const SHEET_PAD: u16 = 20;
const WHEEL_INTERVAL: Duration = Duration::from_millis(240);
const WHEEL_THRESHOLD: f32 = 60.;

#[derive(PartialEq, Clone, Copy)]
struct Sheet {
    width: u32,
    height: u32,
    typeface: Typeface,
    spread: bool,
}

impl Sheet {
    fn image_height(self, images: &Images, url: &str, alt: &str) -> u32 {
        if images.contains_key(url) {
            (self.height / 2).min(self.width * 5 / 8)
        } else if alt.trim().is_empty() {
            0
        } else {
            // Alt text is useful even without a connection.
            self.measure(
                alt.chars().take(160).collect::<String>().as_str(),
                PageStyle::Body,
            )
            .min(self.height)
        }
    }

    fn measure(self, value: &str, style: PageStyle) -> u32 {
        type Paragraph = <cosmic::Renderer as shaping::Renderer>::Paragraph;
        let (font, size, leading) = self.typeface.metrics(style);
        let (x, y) = Typeface::insets(style);
        let measure = |value, width: f32| {
            Paragraph::with_text(shaping::Text {
                content: value,
                bounds: Size::new((width - 2. * x as f32).max(1.), f32::INFINITY),
                size: size.into(),
                font,
                line_height: leading.into(),
                align_x: Default::default(),
                align_y: alignment::Vertical::Top,
                shaping: Shaping::Advanced,
                wrapping: Wrapping::WordOrGlyph,
                ellipsize: Ellipsize::None,
            })
            .min_height()
            .ceil() as u32
                + 2 * u32::from(y)
        };
        if matches!(style, PageStyle::TableRow { .. }) {
            let width = (self.width as f32 / value.split('\t').count() as f32).floor();
            value
                .split('\t')
                .map(|cell| measure(cell, width))
                .max()
                .unwrap_or(0)
        } else {
            measure(value, self.width as f32)
        }
    }
}

#[derive(Default)]
pub(super) struct Layout {
    sheet: Option<Sheet>,
    loaded_images: usize,
    pages: Vec<Page>,
    starts: Vec<usize>,
    index: usize,
    anchor: usize,
    // Keep the exact scroll progress for a round trip, and the matching
    // text offset when the scroll layout has been measured.
    target: Option<(f32, Option<usize>)>,
    prior_progress: f32,
    wheel: Wheel,
}

#[derive(Default)]
struct Wheel {
    pending: Option<(Instant, f32)>,
    last_turn: Option<(Instant, bool)>,
}

// The pinned iced MouseArea publishes each wheel event twice. Listen below
// the sheets so each delta counts once and overflowing text scrolls first.
struct PageWheel;

impl canvas::Program<Msg, cosmic::Theme, cosmic::Renderer> for PageWheel {
    type State = ();

    fn update(
        &self,
        _: &mut (),
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Msg>> {
        let canvas::Event::Mouse(mouse::Event::WheelScrolled { delta }) = event else {
            return None;
        };
        // A selectable paragraph or link can put the cursor over the layer above.
        cursor
            .land()
            .is_over(bounds)
            .then(|| canvas::Action::publish(Msg::Wheel(*delta)).and_capture())
    }

    fn draw(
        &self,
        _: &(),
        _: &cosmic::Renderer,
        _: &cosmic::Theme,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry<cosmic::Renderer>> {
        Vec::new()
    }
}

// Ignore whitespace removed by the page splitter at line boundaries.
pub(super) fn text_length(text: &str) -> usize {
    text.split_whitespace().map(str::len).sum()
}

fn page_length(page: &Page) -> usize {
    page.chunks
        .iter()
        .map(|chunk| match chunk {
            PageChunk::Text { text, .. } => text_length(text),
            PageChunk::Image { .. } => 1,
        })
        .sum()
}

fn page_starts(pages: &[Page]) -> Vec<usize> {
    let mut start = 0;
    pages
        .iter()
        .map(|page| {
            let current = start;
            start += page_length(page).max(1);
            current
        })
        .collect()
}

// Use exactly the same non-whitespace byte offsets as the page splitter.
// A section can land on a different page after resizing or changing fonts.
pub(super) fn sections(doc: &Document) -> Vec<contents::Section> {
    let mut offset = 0;
    let mut entries = Vec::new();
    for (index, block) in doc.blocks.iter().enumerate() {
        if let Some((style, value, _)) = block.as_text() {
            if let PageStyle::Heading(level) = style
                && !value.trim().is_empty()
            {
                entries.push(contents::Section {
                    block: index,
                    offset,
                    level,
                    title: value.to_owned(),
                });
            }
            offset += text_length(value);
        } else {
            offset += 1;
        }
    }
    entries
}

fn page_at(starts: &[usize], anchor: usize) -> usize {
    starts
        .partition_point(|&start| start <= anchor)
        .saturating_sub(1)
}

// The paginator may split a paragraph across the original fold. Locate that
// block from the end so a new fold can restore its whitespace and link spans.
fn crossing_block(doc: &Document, right: &Page) -> Option<PageChunk> {
    let mut remaining = page_length(right);
    for block in doc.blocks.iter().rev() {
        let Some((style, text, links)) = block.as_text() else {
            remaining = remaining.checked_sub(1)?;
            if remaining == 0 {
                break;
            }
            continue;
        };
        let length = text_length(text);
        if remaining < length {
            return Some(PageChunk::Text {
                style,
                text: text.to_owned(),
                links: links.to_vec(),
            });
        }
        remaining -= length;
        if remaining == 0 {
            break;
        }
    }
    None
}

// Only reconsider a short final right page. Never redistribute earlier
// spreads or split a block just to make the two columns equally tall.
fn balance_last_spread(
    pages: &mut [Page],
    doc: &Document,
    height: u32,
    measure: impl Fn(&PageChunk) -> u32,
) {
    if !pages.len().is_multiple_of(2) {
        return;
    }
    let [.., left, right] = pages else { return };
    let gap = u32::from(GAP);
    if left.chunks.len() < 2
        || right.chunks.is_empty()
        || left.chunks.iter().chain(&right.chunks).any(|chunk| {
            matches!(
                chunk,
                PageChunk::Text {
                    style: PageStyle::TableRow { .. },
                    ..
                }
            )
        })
    {
        return;
    }
    let right_height = right.chunks.iter().map(|c| measure(c) + gap).sum::<u32>() - gap;
    if right_height * 5 >= height * 2 {
        return;
    }

    let mut chunks = left.chunks.clone();
    let mut tail = right.chunks.as_slice();
    if let Some(whole) = crossing_block(doc, right) {
        // With at least two chunks on the left, the last block starts here.
        // Bail out if the original text and both fragments don't agree.
        let Some(last) = chunks.last_mut() else {
            return;
        };
        let (
            PageChunk::Text { text: a, .. },
            PageChunk::Text { text: b, .. },
            PageChunk::Text { text, .. },
        ) = (&*last, &tail[0], &whole)
        else {
            return;
        };
        if !text.starts_with(a)
            || !text.ends_with(b)
            || text_length(a) + text_length(b) != text_length(text)
        {
            return;
        }
        *last = whole;
        tail = &tail[1..];
    }
    chunks.extend_from_slice(tail);
    let heights: Vec<_> = chunks.iter().map(|c| measure(c) + gap).collect();
    let total = heights.iter().sum::<u32>();
    let mut best = None;
    let mut difference = total.saturating_sub(2 * (right_height + gap));
    let mut before = 0;
    for cut in 1..left.chunks.len() {
        before += heights[cut - 1];
        let after = total - before;
        if after > height + gap || before.abs_diff(after) >= difference {
            continue;
        }
        let previous = &chunks[cut - 1];
        let list_item = |c: &PageChunk| {
            matches!(
                c,
                PageChunk::Text {
                    style: PageStyle::ListItem,
                    ..
                }
            )
        };
        if matches!(
            previous,
            PageChunk::Text {
                style: PageStyle::Heading(_),
                ..
            }
        ) || (list_item(previous) && list_item(&chunks[cut]))
        {
            continue;
        }
        best = Some(cut);
        difference = before.abs_diff(after);
    }
    if let Some(cut) = best {
        right.chunks = chunks.split_off(cut);
        left.chunks = chunks;
    }
}

impl Layout {
    pub(super) fn section_page(&self, anchor: usize) -> usize {
        page_at(&self.starts, anchor) + 1
    }

    pub(super) fn current_anchor(&self) -> usize {
        self.anchor
    }

    fn step(&self) -> usize {
        if self.sheet.is_some_and(|s| s.spread) {
            2
        } else {
            1
        }
    }

    fn reflow(&mut self, sheet: Sheet, story: &Story, images: &Images) {
        // The reader cache grows only during this story. Document changes
        // replace the entire layout. Repaginate around the same text anchor.
        if self.sheet != Some(sheet) || self.loaded_images != images.len() {
            self.loaded_images = images.len();
            self.prior_progress = self.position();
            self.wheel = Wheel::default();
            self.pages = paginate_with_images(
                &story.doc,
                sheet.height,
                GAP.into(),
                |url, alt| sheet.image_height(images, url, alt),
                |value, style| sheet.measure(value, style),
            );
            if sheet.spread {
                balance_last_spread(
                    &mut self.pages,
                    &story.doc,
                    sheet.height,
                    |chunk| match chunk {
                        PageChunk::Text { text, style, .. } => sheet.measure(text, *style),
                        PageChunk::Image { url, alt } => sheet.image_height(images, url, alt),
                    },
                );
            }
            self.starts = page_starts(&self.pages);
            self.sheet = Some(sheet);
        }
        // Until the reader actually turns a page, retain the exact scroll
        // position. A wider, single-page spread would otherwise erase it.
        if let Some((target, offset)) = self.target {
            self.anchor = offset.unwrap_or_else(|| {
                (target * self.starts.last().copied().unwrap_or_default() as f32).round() as usize
            });
        }
        self.index = page_at(&self.starts, self.anchor) / self.step() * self.step();
    }

    pub(super) fn saved_anchor(&self) -> Option<u32> {
        match self.target {
            Some((_, offset)) => offset.and_then(|at| at.try_into().ok()),
            None => self.anchor.try_into().ok(),
        }
    }

    pub(super) fn turned_anchor(&self) -> Option<usize> {
        self.target.is_none().then_some(self.anchor)
    }

    pub(super) fn restore(&mut self, anchor: Option<u32>, progress: f32) {
        self.prior_progress = progress;
        if let Some(anchor) = anchor {
            self.target = None;
            self.anchor = anchor as usize;
        } else {
            self.seek(progress, None);
        }
    }

    pub(super) fn seek(&mut self, progress: f32, offset: Option<usize>) {
        self.wheel = Wheel::default();
        self.target = Some((progress, offset));
        if let Some(at) = offset {
            self.anchor = at;
        }
    }

    pub(super) fn position(&self) -> f32 {
        if let Some((target, _)) = self.target {
            return target;
        }
        // A byte anchor has no proportional meaning before the first layout
        // or while the entire article fits on one page.
        if self.starts.len() < 2 {
            return if self.anchor == 0 {
                0.
            } else {
                self.prior_progress
            };
        }
        // An even-length book ends on a left/right pair. Count the pair
        // as complete without discarding the exact text anchor.
        if self.index > 0 && self.index + self.step() >= self.pages.len() {
            return 1.;
        }
        let end = self.starts.last().copied().unwrap_or_default().max(1);
        (self.anchor as f32 / end as f32).min(1.)
    }

    pub(super) fn jump(&mut self, anchor: usize) {
        self.wheel = Wheel::default();
        self.target = None;
        self.anchor = anchor;
        self.index = page_at(&self.starts, anchor) / self.step() * self.step();
    }

    pub(super) fn turn(&mut self, forward: bool) -> bool {
        self.wheel = Wheel::default();
        let next = if forward {
            self.index + self.step()
        } else {
            self.index.saturating_sub(self.step())
        };
        if next == self.index || next >= self.pages.len() {
            return false;
        }
        self.index = next;
        self.target = None;
        self.anchor = self.starts[next];
        true
    }

    pub(super) fn wheel(&mut self, delta: ScrollDelta) {
        self.wheel_at(delta, Instant::now());
    }

    fn wheel_at(&mut self, delta: ScrollDelta, now: Instant) {
        let (x, y) = match delta {
            ScrollDelta::Pixels { x, y } => (x, y),
            ScrollDelta::Lines { x, y } => (x * 72., y * 72.),
        };
        let motion = if x.abs() > y.abs() { x } else { y };
        if !motion.is_finite() || motion == 0. {
            return;
        }
        let forward = motion < 0.;
        // Suppress inertia from a successful turn, never a reversal or a
        // turn away from a boundary. Don't carry partial gestures across idle time.
        if self.wheel.last_turn.is_some_and(|(at, direction)| {
            direction == forward && now.duration_since(at) < WHEEL_INTERVAL
        }) {
            self.wheel.pending = None;
            return;
        }
        let mut total = motion;
        if let Some((at, previous)) = self.wheel.pending
            && now.duration_since(at) < WHEEL_INTERVAL
            && previous.signum() == motion.signum()
        {
            total += previous;
        }
        if total.abs() < WHEEL_THRESHOLD {
            self.wheel.pending = Some((now, total));
        } else if self.turn(forward) {
            self.wheel.last_turn = Some((now, forward));
        }
    }
}

impl Reading {
    pub(super) fn page_view<'a>(
        &self,
        article: &'a FullArticle,
        story: &'a Story,
        size: Size,
        images: &Images,
        next: Option<UpNext<'a>>,
    ) -> Element<'a, Msg> {
        let spread = self.book && size.width >= 1000.;
        let outer = if self.book { 16 } else { 0 };
        let column = if spread {
            (size.width - 2. * outer as f32 - GUTTER as f32) / 2.
        } else {
            size.width - 2. * outer as f32
        };
        let margin = self.style.margin(column);
        // Reserve the running header, bottom navigation and paper margins.
        let width = (column - 2. * margin as f32)
            .clamp(96., self.style.max_width().min(700.))
            .floor();
        let height = (size.height - 92. - 2. * SHEET_PAD as f32).max(96.).floor();
        let sheet = Sheet {
            width: width as u32,
            height: height as u32,
            typeface: Typeface::new(self.zoom, width, self.style),
            spread,
        };
        let mut layout = self.pages.borrow_mut();
        layout.reflow(sheet, story, images);
        let count = layout.pages.len();
        let start = layout.index;
        let end = (start + layout.step()).min(count);
        if let Some(index) = self.contents {
            return self.contents_view(story, index, Some(&layout));
        }
        let mut row = widget::Row::new().spacing(GUTTER).height(Length::Fill);
        for (offset, page) in layout.pages[start..end].iter().enumerate() {
            let mut marks = self.marks(layout.starts[start + offset]);
            let mut body = widget::Column::new().width(Length::Fill).spacing(GAP);
            let mut table = None;
            for chunk in &page.chunks {
                if let PageChunk::Text {
                    style: style @ PageStyle::TableRow { .. },
                    text,
                    links,
                } = chunk
                {
                    let rows = table.take().unwrap_or_else(widget::Column::new);
                    table = Some(rows.push(sheet.typeface.paragraph(
                        *style,
                        text.clone(),
                        links,
                        &mut marks,
                    )));
                    continue;
                }
                if let Some(rows) = table.take() {
                    body = body.push(rows);
                }
                match chunk {
                    PageChunk::Text { style, text, links } => {
                        body = body.push(sheet.typeface.paragraph(
                            *style,
                            text.clone(),
                            links,
                            &mut marks,
                        ));
                    }
                    PageChunk::Image { url, alt } => {
                        marks.image();
                        let height = sheet.image_height(images, url, alt);
                        if height > 0
                            && let Some(image) =
                                picture(images, url, alt, Length::Fixed(height as f32))
                        {
                            body = body.push(image);
                        }
                    }
                }
            }
            if let Some(rows) = table {
                body = body.push(rows);
            }
            // Also allow a scroll fallback for exceptionally short tiled
            // windows and fonts whose fallback glyphs exceed a line box.
            let paper = widget::container(
                widget::scrollable(body)
                    .name(format!("Page {} of {count}", start + offset + 1))
                    .height(Length::Fill),
            )
            .padding([SHEET_PAD, margin])
            .width(width + 2. * margin as f32)
            .height(Length::Fill)
            .class(self.style.paper());
            row = row.push(cosmic::iced::widget::themer(self.style.page_theme(), paper));
        }
        let sheets = widget::container(row)
            .padding([0, outer])
            .center_x(Length::Fill)
            .height(Length::Fill);
        let content = Stack::new()
            .push(sheets)
            .push_under(canvas(PageWheel).width(Length::Fill).height(Length::Fill));
        let compact = size.width < 500.;
        let label = if compact {
            format!("{} / {count}", start + 1)
        } else if end > start + 1 {
            format!("Pages {}–{} of {count}", start + 1, end)
        } else {
            format!("Page {} of {count}", start + 1)
        };
        let nav = widget::Row::new()
            .align_y(Alignment::Center)
            .spacing(if compact { 4 } else { 16 })
            .push(
                button::icon(icon::from_name("go-previous-symbolic"))
                    .name("Previous page")
                    .tooltip("Previous page")
                    .on_press_maybe((start > 0).then_some(Msg::Previous)),
            )
            .push(text::heading(label))
            .push(
                button::icon(icon::from_name("go-next-symbolic"))
                    .name("Next page")
                    .tooltip("Next page")
                    .on_press_maybe((end < count).then_some(Msg::Next)),
            );
        // Keep the page arrows in the same place on the last page. Repeated
        // clicks or wheel events should never open another story.
        let mut footer = widget::Row::new().align_y(Alignment::Center).spacing(8);
        if size.width >= 660. {
            footer = footer.push(widget::space().width(Length::Fill));
        }
        footer = footer.push(nav);
        let nav = if end == count
            && let Some(next) = next
        {
            footer.push(next.footer(article, !compact))
        } else if self.book && size.width >= 660. && story.words >= 220 && count > 1 {
            let left = (story.words * (count - start)).div_ceil(count * 220);
            footer.push(
                widget::container(text::caption(if end != count {
                    format!("About {left} min left")
                } else if end == start + 1 {
                    "Last page".to_owned()
                } else {
                    "Last spread".to_owned()
                }))
                .align_right(Length::Fill),
            )
        } else {
            footer.push(widget::space().width(Length::Fill))
        };
        let heading = if self.book && start > 0 && size.width >= 480. {
            format!("{}   ·   {}", article.feed_name, article.title)
        } else if size.width < 480. {
            article.feed_name.clone()
        } else {
            format!("{}   ·   {}", article.feed_name, story.meta)
        };
        let top = text::caption_heading(heading)
            .class(theme::Text::Accent)
            .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)));
        widget::Column::new()
            .width(Length::Fill)
            .push(
                widget::determinate_linear(end as f32 / count as f32)
                    .girth(2)
                    .width(Length::Fill),
            )
            .push(
                widget::container(top)
                    .padding([0, 18])
                    .center_x(Length::Fill)
                    .center_y(36),
            )
            .push(content)
            .push(
                widget::container(nav)
                    .padding([0, if compact { 8 } else { 20 }])
                    .center_x(Length::Fill)
                    .center_y(48),
            )
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use feedlizard_reader::paginate;

    fn page(text: &str) -> Page {
        Page {
            chunks: vec![PageChunk::Text {
                text: text.into(),
                style: PageStyle::Body,
                links: vec![],
            }],
        }
    }

    #[test]
    fn short_last_spread_moves_a_section_and_rejoins_a_split_link() {
        let doc = feedlizard_reader::parse_feed_html(
            "<p>One</p><p>Two</p><h2>Section</h2><p>Three</p><p><a href='https://example.org'>four five</a></p>",
            None,
        ).unwrap();
        let measure = |value: &str, _: PageStyle| if value == "four five" { 60 } else { 30 };
        // Four 30px blocks plus four 15px gaps leave one line for 'four'.
        let mut pages = paginate(&doc, 210, GAP.into(), 40, measure);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].chunks.len(), 5);
        balance_last_spread(&mut pages, &doc, 210, |chunk| match chunk {
            PageChunk::Text { text, style, .. } => measure(text, *style),
            PageChunk::Image { .. } => 40,
        });
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].chunks.len(), 2);
        assert_eq!(pages[1].chunks.len(), 3);
        assert!(matches!(
            pages[1].chunks.first(),
            Some(PageChunk::Text {
                style: PageStyle::Heading(2),
                ..
            })
        ));
        assert!(
            matches!(pages[1].chunks.last(), Some(PageChunk::Text { text, links, .. })
            if text == "four five" && links.len() == 1 && links[0].text == *text && links[0].start == 0)
        );
    }

    #[test]
    fn balancing_preserves_earlier_pages_and_never_overfills_the_right() {
        let doc =
            feedlizard_reader::parse_feed_html("<p>One</p><p>Two</p><p>Three</p><p>Four</p>", None)
                .unwrap();
        let mut pages = paginate(&doc, 160, GAP.into(), 40, |_, _| 40);
        pages.splice(..0, [page("Previous"), page("Spread")]);
        let old = pages.clone();
        balance_last_spread(&mut pages, &doc, 160, |_| 40);
        assert_eq!(pages[..2], old[..2]);
        assert_eq!(pages[2..], paginate(&doc, 95, GAP.into(), 40, |_, _| 40));
        let balanced = pages.clone();
        balance_last_spread(&mut pages, &doc, 160, |_| 40);
        assert_eq!(pages, balanced);
        pages.push(page("Last"));
        balance_last_spread(&mut pages, &doc, 160, |_| {
            panic!("single final page should be skipped")
        });
    }

    #[test]
    fn reflow_matches_words_across_different_breaks() {
        let original = page("a boat\non");
        let pages = [page("a"), page("boat on"), page("the water")];
        assert_eq!(page_at(&page_starts(&pages), page_length(&original)), 2);
        assert_eq!(
            page_at(
                &page_starts(&[original, page("the water")]),
                page_length(&pages[0])
            ),
            0
        );
    }

    fn five_pages(spread: bool) -> Layout {
        Layout {
            sheet: Some(Sheet {
                width: 600,
                height: 720,
                spread,
                typeface: Typeface {
                    style: ReaderStyle::default(),
                    zoom: 100,
                    narrow: false,
                    body: Font::DEFAULT,
                    bold: Font::DEFAULT,
                    mono: Font::MONOSPACE,
                },
            }),
            pages: vec![page("a"); 5],
            starts: (0..5).collect(),
            ..Layout::default()
        }
    }

    #[test]
    fn wheel_only_captures_motion_inside_the_paper() {
        use canvas::Program;
        use cosmic::iced::{Point, event::Status};
        let bounds = Rectangle::new(Point::new(300., 100.), Size::new(500., 600.));
        let delta = ScrollDelta::Pixels { x: 0., y: -30. };
        let event = canvas::Event::Mouse(mouse::Event::WheelScrolled { delta });
        let send = |cursor| PageWheel.update(&mut (), &event, bounds, cursor);
        assert!(send(mouse::Cursor::Unavailable).is_none());
        assert!(send(mouse::Cursor::Available(Point::new(200., 200.))).is_none());
        let over_text = mouse::Cursor::Levitating(Point::new(400., 200.));
        let (msg, _, status) = send(over_text).unwrap().into_inner();
        assert_eq!(status, Status::Captured);
        let Some(Msg::Wheel(motion)) = msg else {
            panic!("wheel missing")
        };
        let mut layout = five_pages(false);
        let now = Instant::now();
        layout.wheel_at(motion, now);
        assert_eq!(layout.index, 0);
        layout.wheel_at(motion, now);
        assert_eq!(layout.index, 1);
    }

    #[test]
    fn reversing_at_either_boundary_never_locks_the_reader() {
        let now = Instant::now();
        let forward = ScrollDelta::Lines { x: 0., y: -1. };
        let back = ScrollDelta::Lines { x: 0., y: 1. };
        for spread in [false, true] {
            let mut layout = five_pages(spread);
            layout.wheel_at(back, now);
            layout.wheel_at(forward, now);
            assert_eq!(layout.index, layout.step());
            layout.wheel_at(forward, now + Duration::from_millis(15));
            assert_eq!(layout.index, layout.step(), "ignore same-direction inertia");
            layout.wheel_at(back, now + Duration::from_millis(30));
            assert_eq!(layout.index, 0, "allow an immediate correction");

            while layout.turn(true) {}
            layout.wheel_at(forward, now + WHEEL_INTERVAL);
            layout.wheel_at(back, now + WHEEL_INTERVAL);
            assert_eq!(layout.index, 4 - layout.step());
            assert_eq!(layout.anchor, layout.index);
        }
    }

    #[test]
    fn partial_wheel_motion_expires_and_resets_on_reversal_or_manual_turn() {
        let mut layout = five_pages(false);
        let now = Instant::now();
        let swipe = |x| ScrollDelta::Pixels { x, y: 1. };
        layout.wheel_at(swipe(-35.), now);
        let later = now + Duration::from_secs(1);
        layout.wheel_at(swipe(-35.), later);
        assert_eq!(layout.index, 0);
        layout.wheel_at(swipe(10.), later);
        layout.wheel_at(swipe(-35.), later);
        assert_eq!(layout.index, 0);
        layout.wheel_at(swipe(-25.), later);
        assert_eq!(layout.index, 1);
        layout.wheel_at(swipe(40.), later);
        layout.turn(true);
        layout.wheel_at(swipe(40.), later);
        assert_eq!(layout.index, 2);
        layout.wheel_at(swipe(20.), later);
        assert_eq!(layout.index, 1);
    }

    #[test]
    fn contents_use_offsets_that_survive_reflow() {
        let doc = feedlizard_reader::parse_feed_html(
            "<h1>Title</h1><p>Two words</p><h2>Étape</h2>",
            None,
        )
        .unwrap();
        let entries = sections(&doc);
        assert_eq!(
            entries
                .iter()
                .map(|s| (s.block, s.offset, s.title.as_str()))
                .collect::<Vec<_>>(),
            [(0, 0, "Title"), (2, 13, "Étape")]
        );
        let mut layout = five_pages(true);
        layout.starts = vec![0, 4, 9, 13, 18];
        layout.jump(entries[1].offset);
        assert_eq!(layout.index, 2);
        assert_eq!(layout.saved_anchor(), Some(13));
        assert_eq!(page_at(&[0, 7, 14, 19], layout.anchor), 1);
    }

    #[test]
    fn last_pair_of_pages_is_complete_but_keeps_its_anchor() {
        let mut layout = five_pages(true);
        layout.starts.pop();
        layout.pages.pop();
        assert!(layout.turn(true));
        assert_eq!(layout.position(), 1.);
        assert_eq!(layout.saved_anchor(), Some(2));
        assert!(layout.turn(false));
        assert_eq!(layout.position(), 0.);
    }

    #[test]
    fn double_page_turns_stop_at_the_last_odd_page() {
        let mut layout = five_pages(true);
        layout.turn(false);
        assert_eq!(layout.index, 0);
        layout.turn(true);
        assert_eq!(layout.index, 2);
        layout.turn(true);
        assert_eq!(layout.index, 4);
        assert_eq!(layout.position(), 1.);
        layout.turn(true);
        assert_eq!(layout.index, 4);
        layout.turn(false);
        assert_eq!(layout.index, 2);
        assert_eq!(layout.anchor, 2);
    }
}
