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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Finish {
    AfterText,
    Header,
    Footer,
}

#[derive(Default)]
pub(super) struct Layout {
    sheet: Option<Sheet>,
    loaded_images: usize,
    // The same page number can represent different content after reflow.
    edition: Option<widget::Id>,
    pages: Vec<Page>,
    starts: Vec<usize>,
    index: usize,
    anchor: usize,
    // A preview is a text offset, independent of the position written to
    // storage. Both can survive a resize, zoom or late image decode.
    preview: Option<Preview>,
    undo: Option<JumpOrigin>,
    // Keep the exact scroll progress for a round trip, and the matching
    // text offset when the scroll layout has been measured.
    target: Option<(f32, Option<usize>)>,
    prior_progress: f32,
    wheel: Wheel,
    flight: Option<turn::Flight>,
    mode: PageTurn,
}

// Page indices go stale on reflow. Keep the original text position and
// any precise scroll target so Undo can restore either kind of bookmark.
struct JumpOrigin {
    id: widget::Id,
    anchor: usize,
    target: Option<(f32, Option<usize>)>,
    progress: f32,
}

#[derive(Clone, Copy)]
struct Preview {
    offset: usize,
    // Keep a typed number separate from the text address. An invalid number
    // leaves the last readable page on screen until the reader corrects it.
    number: Option<usize>,
}

impl Preview {
    fn at(offset: usize) -> Self {
        Self {
            offset,
            number: None,
        }
    }

    fn invalid_number(self, count: usize) -> Option<usize> {
        self.number.filter(|n| !(1..=count).contains(n))
    }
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
            self.cancel_turn();
            self.edition = Some(widget::Id::unique());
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
            let starts = page_starts(&self.pages);
            if starts != self.starts
                && let Some(preview) = &mut self.preview
            {
                // Valid input follows the same text after reflow. Never silently
                // accept a different page when the user entered an invalid number.
                if let Some(n) = preview.invalid_number(self.starts.len()) {
                    if let Some(&offset) = n.checked_sub(1).and_then(|i| starts.get(i)) {
                        preview.offset = offset;
                    }
                } else {
                    preview.number = None;
                }
            }
            self.starts = starts;
            self.sheet = Some(sheet);
        }
        self.locate_anchor();
    }

    fn locate_anchor(&mut self) {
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
        self.cancel_turn();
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
        self.cancel_turn();
        self.undo = None;
        self.wheel = Wheel::default();
        self.target = None;
        self.anchor = anchor;
        self.index = page_at(&self.starts, anchor) / self.step() * self.step();
    }

    pub(super) fn jump_with_undo(&mut self, anchor: usize) -> Effect {
        if self.anchor == anchor {
            return Effect::None;
        }
        let id = widget::Id::unique();
        let origin = JumpOrigin {
            id: id.clone(),
            anchor: self.anchor,
            target: self.target,
            progress: self.position(),
        };
        self.jump(anchor);
        self.undo = Some(origin);
        Effect::OfferJumpUndo(id)
    }

    pub(super) fn undo_id(&self) -> Option<widget::Id> {
        self.undo.as_ref().map(|origin| origin.id.clone())
    }

    pub(super) fn clear_undo(&mut self) {
        self.undo = None;
    }

    pub(super) fn finish_undo(&mut self, id: &widget::Id, restore: bool) {
        // A previous article's timeout or click may arrive after a newer jump.
        if self.undo.as_ref().is_some_and(|origin| &origin.id == id)
            && let Some(origin) = self.undo.take()
            && restore
        {
            // The drag still points at the page we jumped to. Its late
            // release must not overwrite the bookmark restored by Undo.
            self.cancel_turn();
            self.wheel = Wheel::default();
            self.anchor = origin.anchor;
            self.target = origin.target;
            self.prior_progress = origin.progress;
            self.locate_anchor();
        }
    }

    pub(super) fn previewing(&self) -> bool {
        self.preview.is_some()
    }

    fn visible_index(&self) -> usize {
        self.preview.map_or(self.index, |preview| {
            page_at(&self.starts, preview.offset) / self.step() * self.step()
        })
    }

    // Short stories can fit entirely on screen. In that case put the
    // check below the last line so it reads as an end mark.
    fn finish(&self, width: f32) -> Option<Finish> {
        if self.previewing() || self.pages.is_empty() || self.index + self.step() < self.pages.len()
        {
            None
        } else if self.index == 0 {
            Some(Finish::AfterText)
        } else if width < 660. {
            Some(Finish::Header)
        } else {
            Some(Finish::Footer)
        }
    }

    fn preview_origin(&self) -> Option<f32> {
        let last = self.pages.len().saturating_sub(1) / self.step();
        (last > 0).then(|| (self.index / self.step()) as f32 / last as f32)
    }

    pub(super) fn can_preview(&self) -> bool {
        self.pages.len() > self.step()
    }

    pub(super) fn start_preview(&mut self) {
        self.cancel_turn();
        if self.can_preview() {
            self.clear_undo();
            self.wheel = Wheel::default();
            self.preview = Some(Preview::at(self.anchor));
        }
    }

    pub(super) fn preview_spread(&mut self, spread: usize) {
        if self.previewing()
            && let Some(&offset) = self.starts.get(spread.saturating_mul(self.step()))
        {
            self.wheel = Wheel::default();
            self.preview = Some(Preview::at(offset));
        }
    }

    pub(super) fn preview_digit(&mut self, digit: Option<u8>) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        let current = preview.number.unwrap_or(0);
        preview.number = match digit {
            Some(d @ 0..=9) if current <= self.starts.len() => {
                Some(current.saturating_mul(10).saturating_add(d as usize))
            }
            Some(_) => return,
            None if preview.number.is_none() => return,
            None => (current >= 10).then_some(current / 10),
        };
        self.wheel = Wheel::default();
        match preview.number {
            Some(n) if (1..=self.starts.len()).contains(&n) => preview.offset = self.starts[n - 1],
            None => preview.offset = self.anchor,
            _ => {}
        }
    }

    pub(super) fn preview_edge(&mut self, last: bool) {
        let end = self.pages.len().saturating_sub(1) / self.step();
        self.preview_spread(if last { end } else { 0 });
    }

    pub(super) fn end_preview(&mut self, commit: bool) -> Effect {
        // Staying on the current spread must preserve a more precise saved
        // position, including a scroll target in the middle of a paragraph.
        let Some(preview) = self.preview else {
            return Effect::None;
        };
        if commit && preview.invalid_number(self.pages.len()).is_some() {
            return Effect::None;
        }
        // A typed page can explicitly target the right half of this spread.
        let moved = self.visible_index() != self.index
            || preview
                .number
                .is_some_and(|n| n != self.section_page(self.anchor));
        self.wheel = Wheel::default();
        self.preview = None;
        if commit && moved {
            self.jump_with_undo(preview.offset)
        } else {
            Effect::None
        }
    }

    pub(super) fn dragging(&self) -> bool {
        self.flight.as_ref().is_some_and(|f| f.settle.is_none())
    }

    pub(super) fn cancel_turn(&mut self) {
        self.flight = None;
    }

    pub(super) fn finish_turn(&mut self, id: &widget::Id) {
        if self.flight.as_ref().is_some_and(|f| &f.id == id) {
            self.cancel_turn();
        }
    }

    pub(super) fn grab(&mut self, id: widget::Id, forward: bool, corner: f32) {
        if self.previewing() {
            return;
        }
        let next = if forward {
            self.index + self.step()
        } else {
            self.index.saturating_sub(self.step())
        };
        if next != self.index && next < self.pages.len() {
            self.wheel = Wheel::default();
            self.flight = Some(turn::Flight {
                id,
                from: self.index,
                to: next,
                corner,
                settle: None,
            });
        }
    }

    pub(super) fn release(&mut self, id: &widget::Id, progress: Option<(f32, bool)>) {
        let Some(flight) = &mut self.flight else {
            return;
        };
        if &flight.id != id || flight.settle.is_some() {
            return;
        }
        let Some((progress, commit)) = progress else {
            self.cancel_turn();
            return;
        };
        let destination = flight.to;
        flight.settle = Some((progress, commit));
        if self.mode == PageTurn::Instant || progress == 0. || progress == 1. {
            self.cancel_turn();
        }
        if commit {
            self.commit_turn(destination);
        }
    }

    fn commit_turn(&mut self, next: usize) {
        self.wheel = Wheel::default();
        self.clear_undo();
        self.index = next;
        self.target = None;
        self.anchor = self.starts[next];
    }

    pub(super) fn turn(&mut self, forward: bool) -> bool {
        self.wheel = Wheel::default();
        let start = self.visible_index();
        let next = if forward {
            start + self.step()
        } else {
            start.saturating_sub(self.step())
        };
        if let Some(preview) = &mut self.preview {
            preview.number = None;
        }
        if next == start || next >= self.pages.len() {
            return false;
        }
        if let Some(preview) = &mut self.preview {
            preview.offset = self.starts[next];
        } else {
            // Commit immediately. Repeated keys always advance from the
            // latest position, even if a prior frame has not painted yet.
            self.flight = (self.mode != PageTurn::Instant).then(|| turn::Flight {
                id: widget::Id::unique(),
                from: start,
                to: next,
                corner: 0.85,
                settle: Some((0., true)),
            });
            self.commit_turn(next);
        }
        true
    }

    pub(super) fn wheel(&mut self, delta: ScrollDelta) {
        self.wheel_at(delta, Instant::now());
    }

    fn wheel_at(&mut self, delta: ScrollDelta, now: Instant) {
        if self.dragging() {
            return;
        }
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

fn preview_section<'a>(
    sections: &'a [contents::Section],
    starts: &[usize],
    page: usize,
) -> Option<&'a contents::Section> {
    let start = starts[page];
    let first = sections.partition_point(|s| s.offset < start);
    // A few words carried over from a previous section should not give
    // the entire new page the old heading. Never look into the next page.
    sections
        .get(first)
        .filter(|s| {
            s.offset - start <= 60 && starts.get(page + 1).is_none_or(|&end| s.offset < end)
        })
        .or_else(|| first.checked_sub(1).and_then(|i| sections.get(i)))
}

fn counter_width(count: usize, compact: bool, spread: bool) -> u16 {
    let digit_width = (count.max(1).ilog10() as u16 + 1) * 10;
    if compact {
        40 + 2 * digit_width
    } else if spread {
        96 + 3 * digit_width
    } else {
        80 + 2 * digit_width
    }
}

// Paint below the slider track. The slider keeps its normal hit area
// and owns all pointer, keyboard and accessibility interactions.
struct OriginMark(f32);

impl canvas::Program<Msg, cosmic::Theme, cosmic::Renderer> for OriginMark {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &cosmic::Renderer,
        theme: &cosmic::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry<cosmic::Renderer>> {
        use cosmic::iced::Point;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let half = (bounds.width / 2.).min(5.);
        let x = (bounds.width * self.0).clamp(half, bounds.width - half);
        let y = bounds.height / 2. + 6.;
        let pin = canvas::Path::new(|path| {
            path.move_to(Point::new(x, y));
            path.line_to(Point::new(x + half, y + 7.));
            path.line_to(Point::new(x - half, y + 7.));
            path.close();
        });
        let accent: cosmic::iced::Color = theme.cosmic().accent_text_color().into();
        frame.fill(&pin, accent);
        vec![frame.into_geometry()]
    }
}

fn preview_bar(layout: &Layout, compact: bool, label: String) -> Element<'static, Msg> {
    let step = layout.step();
    let last = layout.pages.len().saturating_sub(1) / step;
    let selected = layout.visible_index() / step;
    let from = layout.section_page(layout.anchor);
    let mut bar = widget::Row::new()
        .align_y(Alignment::Center)
        .spacing(if compact { 8 } else { 16 })
        .push(
            button::text("Cancel")
                .tooltip(format!("Return to page {from} (Esc)"))
                .on_press(Msg::Back),
        );
    if let Some(origin) = layout.preview_origin() {
        let slider = widget::slider(0..=last as u32, selected as u32, Msg::PreviewAt)
            .height(32)
            .name(format!("Preview pages, starting on page {from}"));
        bar = bar.push(
            Stack::new().push(slider).push_under(
                canvas(OriginMark(origin))
                    .width(Length::Fill)
                    .height(Length::Fill),
            ),
        );
    } else {
        bar = bar.push(widget::space().width(Length::Fill));
    }
    if !compact {
        // Changing the page number while dragging must not move the slider.
        let counter = text::caption_heading(label).class(theme::Text::Accent);
        bar = bar.push(widget::container(counter).center_x(counter_width(
            layout.pages.len(),
            false,
            step == 2,
        )));
    }
    let go = button::suggested(if compact { "Go" } else { "Go here" })
        .tooltip("Read from this page (Enter)")
        .on_press_maybe(
            layout
                .preview
                .is_some_and(|p| p.invalid_number(layout.pages.len()).is_none())
                .then_some(Msg::AcceptPage),
        );
    widget::container(widget::container(bar.push(go)).max_width(720))
        .center_x(Length::Fill)
        .into()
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
        let mode = self.style.turn.effective(self.reduced_motion);
        if mode != layout.mode {
            layout.cancel_turn();
            layout.mode = mode;
        }
        layout.reflow(sheet, story, images);
        let count = layout.pages.len();
        let start = layout.visible_index();
        let end = (start + layout.step()).min(count);
        if let Some(index) = self.contents {
            return self.contents_view(story, index, Some(&layout));
        }
        let finish = layout.finish(size.width);
        let sheets = |start: usize| -> Element<'a, Msg> {
            let end = (start + layout.step()).min(count);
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
                if finish == Some(Finish::AfterText) && start + offset + 1 == count {
                    body = body.push(
                        widget::container(up_next::finished_reading(self.style.link()))
                            .center_x(Length::Fill),
                    );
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
            widget::container(row)
                .center_x(Length::Fill)
                .height(Length::Fill)
                .into()
        };
        // During a turn the opaque snapshot completely covers the live
        // sheets. Do not paint or hit-test links behind the moving paper.
        let turning = layout.flight.is_some() && mode != PageTurn::Instant;
        let visible: Element<'_, Msg> = if turning {
            cosmic::iced::widget::Space::new()
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        } else {
            sheets(start)
        };
        let mut content = Stack::new()
            // Give the moving sheet its own clip bounds. When switching
            // layers, tiny-skia can then repaint the spread once instead
            // of compositing the same bitmap for each departing paragraph.
            .clip(turning)
            .push(visible)
            .push_under(canvas(PageWheel).width(Length::Fill).height(Length::Fill));
        if !layout.previewing() && layout.can_preview() {
            let paper = width + 2. * margin as f32;
            let span = |pair| {
                if pair {
                    2. * paper + GUTTER as f32
                } else {
                    paper
                }
            };
            // Keep a lone final sheet centered. Treat the complete row as
            // one surface for that transition instead of inventing a page.
            let pair = spread
                && layout
                    .flight
                    .as_ref()
                    .is_some_and(|f| f.to.max(f.from) + 1 < count);
            let overlay = turn::Surface::new(
                mode,
                layout.flight.clone(),
                sheets,
                turn::Edges {
                    edition: if self.finding() {
                        None
                    } else {
                        layout.edition.clone()
                    },
                    index: start,
                    step: layout.step(),
                    spread: pair,
                    width: span(spread),
                    visible: span(end - start == 2),
                    margin: margin as f32,
                    enabled: [start > 0, end < count],
                },
            );
            content = content.push(Element::new(overlay));
        }
        let compact = size.width < 500.;
        let heading = if let Some(preview) = layout.preview {
            // Use the requested page even when it's on the right of a spread.
            let page = page_at(&layout.starts, preview.offset);
            let section = preview_section(&story.sections, &layout.starts, page);
            let title = section.map_or(article.title.as_str(), |section| section.title.as_str());
            if let Some(n) = preview.invalid_number(count) {
                format!("Page {n} unavailable   ·   Choose 1–{count}")
            } else if let Some(n) = preview.number {
                format!("Go to page {n} of {count}   ·   {title}")
            } else if compact {
                format!("Preview   ·   {} / {count}   ·   {title}", start + 1)
            } else {
                format!("Preview   ·   {title}")
            }
        } else if self.book && start > 0 && size.width >= 480. {
            format!("{}   ·   {}", article.feed_name, article.title)
        } else if size.width < 480. {
            article.feed_name.clone()
        } else {
            format!("{}   ·   {}", article.feed_name, story.meta)
        };
        let nav = self.page_footer(&layout, article, story, size.width, next);
        let status: Element<'_, Msg> = if finish == Some(Finish::Header) {
            up_next::finished_reading(theme::active().cosmic().accent_text_color().into())
        } else {
            let label = if layout.undo.is_some() {
                format!("Jumped to page {}", layout.section_page(layout.anchor))
            } else {
                heading
            };
            text::caption_heading(label)
                .class(theme::Text::Accent)
                .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
                .into()
        };
        let top: Element<'_, Msg> = if let Some(origin) = &layout.undo {
            let from = layout.section_page(origin.anchor);
            widget::Row::new()
                .align_y(Alignment::Center)
                .spacing(12)
                .push(status)
                .push(
                    button::text("Undo")
                        .leading_icon(icon::from_name("edit-undo-symbolic"))
                        .padding([2, 6])
                        .tooltip(format!("Return to page {from} (Ctrl+Z)"))
                        .on_press(Msg::UndoJump(origin.id.clone())),
                )
                .into()
        } else {
            status
        };
        widget::Column::new()
            .width(Length::Fill)
            .push(reading_progress(end as f32 / count.max(1) as f32))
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

    fn page_footer<'a>(
        &self,
        layout: &Layout,
        article: &FullArticle,
        story: &Story,
        width: f32,
        next: Option<UpNext<'a>>,
    ) -> Element<'a, Msg> {
        let count = layout.pages.len();
        let start = layout.visible_index();
        let end = (start + layout.step()).min(count);
        let compact = width < 500.;
        let label = if compact {
            format!("{} / {count}", start + 1)
        } else if end > start + 1 {
            format!("Pages {}–{} of {count}", start + 1, end)
        } else {
            format!("Page {} of {count}", start + 1)
        };
        if layout.previewing() {
            return preview_bar(layout, compact, label);
        }
        let counter: Element<'_, Msg> = if layout.can_preview() {
            button::text(label)
                .padding([4, 8])
                .tooltip("Press G to preview, then type a page number")
                .on_press(Msg::PagePreview)
                .into()
        } else {
            text::heading(label).into()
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
            // Reserve the widest label so neither arrow moves when a digit
            // is added or the final spread contains just one page.
            .push(widget::container(counter).center_x(counter_width(
                count,
                compact,
                layout.step() == 2,
            )))
            .push(
                button::icon(icon::from_name("go-next-symbolic"))
                    .name("Next page")
                    .tooltip("Next page")
                    .on_press_maybe((end < count).then_some(Msg::Next)),
            );
        // Keep the page arrows in the same place on the last page. Repeated
        // clicks or wheel events should never open another story.
        let mut footer = widget::Row::new().align_y(Alignment::Center).spacing(8);
        if layout.finish(width) == Some(Finish::Footer) {
            let mark =
                up_next::finished_reading(theme::active().cosmic().accent_text_color().into());
            footer = footer.push(widget::container(mark).width(Length::Fill));
        } else if width >= 660. {
            footer = footer.push(widget::space().width(Length::Fill));
        }
        footer = footer.push(nav);
        let footer = if end == count
            && let Some(next) = next
        {
            footer.push(next.footer(article, !compact))
        } else if self.book && width >= 660. && story.words >= 220 && end < count {
            let left = (story.words * (count - start)).div_ceil(count * 220);
            footer.push(
                widget::container(text::caption(format!("About {left} min left")))
                    .align_right(Length::Fill),
            )
        } else {
            footer.push(widget::space().width(Length::Fill))
        };
        footer.into()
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
    fn wheel_inertia_and_escape_during_a_drag_leave_the_reader_in_place() {
        let mut reader = Reading {
            book: true,
            paged: true,
            ..Reading::default()
        };
        let layout = reader.pages.get_mut();
        *layout = five_pages(false);
        let id = widget::Id::unique();
        layout.grab(id.clone(), true, 1.);
        layout.wheel(ScrollDelta::Lines { x: 0., y: -1. });
        assert!(layout.dragging());
        assert_eq!(layout.index, 0);
        assert_eq!(reader.update(Msg::Back), Effect::None);
        assert!(reader.book);
        let layout = reader.pages.get_mut();
        assert!(layout.flight.is_none());
        layout.release(&id, Some((0.8, true)));
        assert_eq!(layout.index, 0);
    }

    #[test]
    fn undo_during_a_drag_invalidates_the_release_but_expiry_does_not() {
        for undo in [true, false] {
            let mut layout = five_pages(false);
            layout.jump_with_undo(3);
            let id = layout.undo_id().unwrap();
            let press = widget::Id::unique();
            layout.grab(press.clone(), true, 1.);
            layout.finish_undo(&id, undo);
            layout.release(&press, Some((0.7, true)));
            assert_eq!(layout.index, if undo { 0 } else { 4 });
            assert_eq!(layout.saved_anchor(), Some(layout.index as u32));
        }
    }

    #[test]
    fn a_partial_drag_preserves_the_anchor_and_undo_until_committed() {
        let mut layout = five_pages(true);
        layout.jump_with_undo(2);
        let id = widget::Id::unique();
        let undo = layout.undo_id();
        layout.grab(id.clone(), true, 1.);
        assert_eq!(layout.saved_anchor(), Some(2));
        layout.release(&id, Some((0.16, false)));
        assert_eq!(layout.undo_id(), undo);
        assert_eq!(layout.saved_anchor(), Some(2));
        layout.release(&id, Some((0.99, true)));
        assert_eq!(layout.index, 2);
        let next = widget::Id::unique();
        layout.grab(next.clone(), true, -1.);
        layout.finish_turn(&id);
        layout.release(&next, Some((0.6, true)));
        assert_eq!(layout.index, 4);
        assert_eq!(layout.saved_anchor(), Some(4));
        assert!(layout.undo_id().is_none());
        assert!(!layout.turn(true));
        assert!(layout.turn(false));
        layout.finish_turn(&next);
        assert_eq!(layout.flight.as_ref().unwrap().to, 2);
    }

    #[test]
    fn preview_instant_turns_and_interrupted_drags_do_not_animate() {
        let mut layout = five_pages(false);
        layout.mode = PageTurn::Instant;
        let id = widget::Id::unique();
        layout.grab(id.clone(), true, 1.);
        layout.release(&id, Some((0.51, true)));
        assert_eq!(layout.index, 1);
        assert!(layout.turn(true));
        assert!(layout.flight.is_none());
        layout.mode = PageTurn::Lightweight;
        layout.grab(id.clone(), true, 1.);
        layout.release(&id, None);
        assert!(layout.flight.is_none());
        layout.grab(id.clone(), true, 1.);
        layout.start_preview();
        layout.release(&id, Some((0.8, true)));
        assert!(layout.turn(true));
        assert_eq!(layout.index, 2);
        assert_eq!(layout.visible_index(), 3);
        assert!(layout.flight.is_none());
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
    fn undo_recovers_exact_scroll_target_after_reflow_into_spreads() {
        let mut layout = five_pages(false);
        layout.starts = vec![0, 100, 200, 300, 400];
        layout.seek(0.33, Some(137));
        layout.locate_anchor();
        layout.start_preview();
        layout.preview_edge(true);
        assert_eq!(layout.preview_origin(), Some(0.25));
        let Effect::OfferJumpUndo(id) = layout.end_preview(true) else {
            panic!()
        };
        assert_eq!(layout.position(), 1.);
        layout.starts = vec![0, 45, 90, 170, 250];
        layout.sheet.as_mut().unwrap().spread = true;
        layout.locate_anchor();
        layout.finish_undo(&id, true);
        assert_eq!(layout.index, 2);
        assert_eq!(layout.saved_anchor(), Some(137));
        assert_eq!(layout.position(), 0.33);
        assert!(layout.undo_id().is_none());
    }

    #[test]
    fn stale_undo_or_expiry_cannot_change_a_later_jump_or_page_turn() {
        let mut layout = five_pages(false);
        let Effect::OfferJumpUndo(first) = layout.jump_with_undo(2) else {
            panic!()
        };
        let Effect::OfferJumpUndo(second) = layout.jump_with_undo(3) else {
            panic!()
        };
        layout.finish_undo(&first, false);
        layout.finish_undo(&first, true);
        assert_eq!(layout.index, 3);
        assert_eq!(layout.undo_id(), Some(second.clone()));
        layout.finish_undo(&second, false);
        layout.finish_undo(&second, true);
        assert_eq!(layout.index, 3);
        assert!(layout.undo_id().is_none());
        let Effect::OfferJumpUndo(id) = layout.jump_with_undo(0) else {
            panic!()
        };
        layout.turn(true);
        layout.finish_undo(&id, true);
        assert_eq!(layout.index, 1);
        assert!(layout.undo_id().is_none());
    }

    #[test]
    fn marker_tracks_the_saved_spread_and_preview_never_announces_completion() {
        let mut layout = five_pages(true);
        assert_eq!(layout.preview_origin(), Some(0.));
        layout.jump(3);
        assert_eq!(layout.finish(900.), None);
        layout.start_preview();
        layout.preview_edge(true);
        assert_eq!(layout.preview_origin(), Some(0.5));
        assert_eq!(layout.finish(900.), None);
        layout.end_preview(true);
        assert_eq!(layout.finish(900.), Some(Finish::Footer));
        assert_eq!(layout.finish(420.), Some(Finish::Header));
        layout.start_preview();
        assert_eq!(layout.preview_origin(), Some(1.));
        assert_eq!(layout.finish(420.), None);
        layout.preview_edge(false);
        assert_eq!(layout.preview_origin(), Some(1.));
        layout.end_preview(false);
        layout.turn(false);
        assert_eq!(layout.finish(900.), None);
        layout.pages.pop();
        layout.starts.pop();
        assert_eq!(layout.finish(900.), Some(Finish::Footer));
        layout.jump(0);
        layout.pages.truncate(2);
        layout.starts.truncate(2);
        assert_eq!(layout.finish(900.), Some(Finish::AfterText));
        assert_eq!(layout.preview_origin(), None);
    }

    #[test]
    fn undo_is_scoped_to_the_reading_session_and_requires_a_real_jump() {
        let mut reader = Reading::default();
        reader.open(crate::reading::tests::article());
        reader.update(Msg::Pages);
        *reader.pages.get_mut() = five_pages(false);
        reader.update(Msg::PagePreview);
        assert!(matches!(reader.update(Msg::AcceptPage), Effect::None));
        assert!(reader.jump_undo_id().is_none());
        reader.update(Msg::PagePreview);
        reader.update(Msg::PreviewAt(2));
        let Effect::OfferJumpUndo(id) = reader.update(Msg::AcceptPage) else {
            panic!()
        };
        reader.update(Msg::UndoJump(id));
        assert_eq!(reader.pages.borrow().index, 0);
        reader.update(Msg::PagePreview);
        reader.update(Msg::PreviewEdge(true));
        let Effect::OfferJumpUndo(id) = reader.update(Msg::AcceptPage) else {
            panic!()
        };
        reader.leave_reader();
        reader.update(Msg::UndoJump(id));
        assert_eq!(reader.pages.borrow().index, 4);
        assert!(reader.jump_undo_id().is_none());
    }

    #[test]
    fn invalid_page_never_commits_and_backspace_corrects_the_number() {
        let mut layout = five_pages(false);
        layout.pages.resize(15, page("a"));
        layout.starts = (0..15).collect();
        layout.start_preview();
        for digit in [1, 2, 9] {
            layout.preview_digit(Some(digit));
        }
        layout.end_preview(true);
        assert!(layout.previewing());
        assert_eq!(layout.saved_anchor(), Some(0));
        assert_eq!(layout.preview.unwrap().invalid_number(15), Some(129));
        layout.preview_digit(None);
        assert_eq!(layout.visible_index(), 11);
        layout.end_preview(true);
        assert!(!layout.previewing());
        assert_eq!(layout.saved_anchor(), Some(11));
        layout.preview_digit(Some(1));
        assert_eq!(layout.visible_index(), 11);
    }

    #[test]
    fn typed_right_page_on_current_spread_keeps_its_own_anchor() {
        let mut layout = five_pages(true);
        layout.starts = vec![0, 30, 70, 120, 140];
        layout.start_preview();
        layout.preview_digit(Some(2));
        assert_eq!(layout.visible_index(), 0);
        layout.end_preview(true);
        assert_eq!(layout.saved_anchor(), Some(30));
        layout.start_preview();
        layout.preview_digit(Some(0));
        layout.end_preview(true);
        assert!(layout.previewing());
        layout.preview_edge(true);
        assert_eq!(layout.preview.unwrap().number, None);
        layout.end_preview(false);
        assert_eq!(layout.saved_anchor(), Some(30));
        layout.sheet.as_mut().unwrap().spread = false;
        layout.jump(layout.anchor);
        assert_eq!(layout.visible_index(), 1);
    }

    #[test]
    fn preview_heading_follows_a_short_carryover_but_stays_on_target_page() {
        let doc = feedlizard_reader::parse_feed_html(
            "<h1>News</h1><p>Headlines</p><h2>Local</h2><p>Ten</p><h2>World</h2>",
            None,
        )
        .unwrap();
        let headings = sections(&doc);
        let starts = [0, 10, 21];
        assert_eq!(
            preview_section(&headings, &starts, 0).unwrap().title,
            "News"
        );
        assert_eq!(
            preview_section(&headings, &starts, 1).unwrap().title,
            "Local"
        );
        assert_eq!(
            preview_section(&headings, &starts, 2).unwrap().title,
            "World"
        );
        assert_eq!(
            preview_section(&headings, &[0, 10, 13], 1).unwrap().title,
            "News"
        );
    }

    #[test]
    fn skimming_preserves_exact_scroll_target_until_a_different_page_is_accepted() {
        let mut layout = five_pages(false);
        layout.starts = vec![0, 100, 200, 300, 400];
        layout.jump(137);
        layout.seek(0.33, Some(137));
        layout.start_preview();
        layout.preview_edge(true);
        assert_eq!(layout.visible_index(), 4);
        assert!(!layout.turn(true));
        layout.wheel_at(ScrollDelta::Lines { x: 0., y: 1. }, Instant::now());
        assert_eq!(layout.visible_index(), 3);
        assert_eq!(layout.position(), 0.33);
        assert_eq!(layout.saved_anchor(), Some(137));
        layout.end_preview(false);
        assert_eq!(layout.visible_index(), 1);
        layout.start_preview();
        layout.preview_edge(false);
        layout.preview_spread(1);
        layout.end_preview(true);
        assert_eq!(layout.position(), 0.33);
        assert_eq!(layout.saved_anchor(), Some(137));
        assert_eq!(layout.turned_anchor(), None);
    }

    #[test]
    fn preview_follows_text_through_a_change_to_spreads() {
        let mut layout = five_pages(false);
        layout.starts = vec![0, 100, 200, 300, 400];
        layout.start_preview();
        layout.preview_spread(3);
        layout.sheet.as_mut().unwrap().spread = true;
        layout.starts = vec![0, 120, 250, 390, 510];
        assert_eq!(layout.visible_index(), 2);
        assert_eq!(layout.saved_anchor(), Some(0));
        layout.end_preview(true);
        assert_eq!(layout.index, 2);
        assert_eq!(layout.saved_anchor(), Some(300));
        layout.start_preview();
        layout.preview_edge(true);
        layout.preview_spread(usize::MAX);
        assert_eq!(layout.visible_index(), 4);
        layout.end_preview(true);
        assert_eq!(layout.position(), 1.);
        assert_eq!(layout.saved_anchor(), Some(510));
    }

    #[test]
    fn a_single_spread_or_a_stale_slider_message_cannot_start_a_preview() {
        for spread in [true, false] {
            let mut layout = five_pages(spread);
            layout.preview_spread(1);
            assert!(!layout.previewing());
            layout.pages.truncate(layout.step());
            layout.starts.truncate(layout.step());
            layout.start_preview();
            assert!(!layout.previewing());
        }
    }

    #[test]
    fn returning_to_the_library_cancels_preview_and_ignores_late_navigation() {
        let mut reader = Reading::default();
        reader.open(crate::reading::tests::article());
        reader.update(Msg::Pages);
        *reader.pages.get_mut() = five_pages(false);
        reader.update(Msg::Next);
        let before = reader.position();

        reader.update(Msg::PagePreview);
        reader.update(Msg::PreviewEdge(true));
        assert_eq!(reader.pages.borrow().visible_index(), 4);
        reader.leave_reader();
        reader.update(Msg::PreviewAt(2));
        reader.update(Msg::AcceptPage);
        assert!(!reader.previewing());
        assert_eq!(reader.pages.borrow().visible_index(), 1);
        assert_eq!(reader.position(), before);

        reader.update(Msg::Find);
        reader.update(Msg::FindText("summary".into()));
        reader.leave_reader();
        reader.update(Msg::FindReady("summary".into()));
        assert!(!reader.finding());
        assert_eq!(reader.position(), before);
    }

    #[test]
    fn preview_and_find_are_exclusive_and_escape_stays_in_book_view() {
        let mut reader = Reading::default();
        reader.open(crate::reading::tests::article());
        reader.update(Msg::Book);
        *reader.pages.get_mut() = five_pages(true);
        let before = reader.position();
        reader.update(Msg::Find);
        assert!(reader.finding());
        reader.update(Msg::PagePreview);
        assert!(!reader.finding());
        assert!(reader.previewing());
        reader.update(Msg::PreviewEdge(true));
        assert_eq!(reader.position(), before);
        reader.update(Msg::Back);
        assert!(reader.book);
        assert!(!reader.previewing());
        assert_eq!(reader.position(), before);
        reader.update(Msg::PagePreview);
        reader.update(Msg::Next);
        reader.update(Msg::AcceptPage);
        assert_eq!(reader.position().1.anchor, Some(2));
        reader.update(Msg::PagePreview);
        reader.update(Msg::Previous);
        reader.update(Msg::Find);
        assert!(!reader.previewing());
        assert_eq!(reader.position().1.anchor, Some(2));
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
