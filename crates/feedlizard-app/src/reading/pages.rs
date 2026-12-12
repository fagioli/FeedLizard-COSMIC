// SPDX-License-Identifier: MPL-2.0
//! Size the pages with the same text renderer used by the article widgets.
//! A resize or a font change reflows from a stable text offset.
use super::*;
use cosmic::iced::{
    advanced::text::{self as shaping, Ellipsize, EllipsizeHeightLimit, Paragraph as _},
    alignment,
    mouse::ScrollDelta,
    widget::mouse_area,
};
use feedlizard_reader::{Page, PageChunk, paginate};
use std::time::{Duration, Instant};

const GAP: u16 = 15;
const GUTTER: u16 = 12;
const SHEET_PAD: u16 = 20;

#[derive(PartialEq, Clone, Copy)]
struct Sheet {
    width: u32,
    height: u32,
    typeface: Typeface,
    spread: bool,
}

impl Sheet {
    fn image_height(self) -> u32 {
        (self.height / 2).min(self.width * 5 / 8)
    }

    fn measure(self, value: &str, style: PageStyle) -> u32 {
        type Paragraph = <cosmic::Renderer as shaping::Renderer>::Paragraph;
        let (font, size, leading) = self.typeface.metrics(style);
        Paragraph::with_text(shaping::Text {
            content: value,
            bounds: Size::new(self.width as f32, f32::INFINITY),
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
    }
}

#[derive(Default)]
pub(super) struct Layout {
    sheet: Option<Sheet>,
    pages: Vec<Page>,
    starts: Vec<usize>,
    index: usize,
    anchor: usize,
    target: Option<f32>,
    wheel_delta: f32,
    last_turn: Option<Instant>,
}

// Ignore whitespace removed by the page splitter at line boundaries.
fn text_length(text: &str) -> usize {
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
        let (style, text, links): (_, _, &[Link]) = match block {
            Block::Image { .. } => {
                remaining = remaining.checked_sub(1)?;
                if remaining == 0 {
                    break;
                }
                continue;
            }
            Block::Heading { level, text } => (PageStyle::Heading(*level), text, &[]),
            Block::Paragraph { text, links } => (PageStyle::Body, text, links),
            Block::Code(text) => (PageStyle::Code, text, &[]),
            Block::Quote(text) => (PageStyle::Quote, text, &[]),
            Block::ListItem(text) => (PageStyle::ListItem, text, &[]),
        };
        let length = text_length(text);
        if remaining < length {
            return Some(PageChunk::Text {
                style,
                text: text.clone(),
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
    if left.chunks.len() < 2 || right.chunks.is_empty() {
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
    fn step(&self) -> usize {
        if self.sheet.is_some_and(|s| s.spread) {
            2
        } else {
            1
        }
    }

    fn reflow(&mut self, sheet: Sheet, story: &Story) {
        if self.sheet != Some(sheet) {
            self.pages = paginate(
                &story.doc,
                sheet.height,
                GAP.into(),
                sheet.image_height(),
                |value, style| sheet.measure(value, style),
            );
            if sheet.spread {
                balance_last_spread(
                    &mut self.pages,
                    &story.doc,
                    sheet.height,
                    |chunk| match chunk {
                        PageChunk::Text { text, style, .. } => sheet.measure(text, *style),
                        PageChunk::Image { .. } => sheet.image_height(),
                    },
                );
            }
            self.starts = page_starts(&self.pages);
            self.sheet = Some(sheet);
        }
        // Until the reader actually turns a page, retain the exact scroll
        // position. A wider, single-page spread would otherwise erase it.
        if let Some(target) = self.target {
            self.anchor =
                (target * self.starts.last().copied().unwrap_or_default() as f32).round() as usize;
        }
        self.index = page_at(&self.starts, self.anchor) / self.step() * self.step();
    }

    pub(super) fn seek(&mut self, progress: f32) {
        self.target = Some(progress);
    }

    pub(super) fn position(&self) -> f32 {
        if let Some(target) = self.target {
            return target;
        }
        let end = self.starts.last().copied().unwrap_or_default().max(1);
        (self.anchor as f32 / end as f32).min(1.)
    }

    pub(super) fn turn(&mut self, forward: bool) {
        let next = if forward {
            self.index + self.step()
        } else {
            self.index.saturating_sub(self.step())
        };
        if next == self.index || next >= self.pages.len() {
            return;
        }
        self.index = next;
        self.target = None;
        self.anchor = self.starts[next];
    }

    pub(super) fn wheel(&mut self, delta: ScrollDelta) {
        // One trackpad flick can emit dozens of small events.
        if self
            .last_turn
            .is_some_and(|t| t.elapsed() < Duration::from_millis(240))
        {
            return;
        }
        let (x, y) = match delta {
            ScrollDelta::Pixels { x, y } => (x, y),
            ScrollDelta::Lines { x, y } => (x * 72., y * 72.),
        };
        let motion = if x.abs() > y.abs() { x } else { y };
        if self.wheel_delta.signum() != motion.signum() {
            self.wheel_delta = 0.;
        }
        self.wheel_delta += motion;
        if self.wheel_delta.abs() < 60. {
            return;
        }
        self.last_turn = Some(Instant::now());
        self.wheel_delta = 0.;
        self.turn(motion < 0.);
    }
}

impl Reading {
    pub(super) fn page_view<'a>(
        &self,
        article: &'a FullArticle,
        story: &'a Story,
        size: Size,
        images: &Images,
    ) -> Element<'a, Msg> {
        let spread = self.book && size.width >= 1000.;
        let outer = if self.book { 16 } else { 0 };
        let column = if spread {
            (size.width - 2. * outer as f32 - GUTTER as f32) / 2.
        } else {
            size.width - 2. * outer as f32
        };
        let margin = margin(column);
        // Reserve the running header, bottom navigation and paper margins.
        let width = (column - 2. * margin as f32).clamp(96., 700.).floor();
        let height = (size.height - 92. - 2. * SHEET_PAD as f32).max(96.).floor();
        let sheet = Sheet {
            width: width as u32,
            height: height as u32,
            typeface: Typeface::new(self.zoom, width),
            spread,
        };
        let mut layout = self.pages.borrow_mut();
        layout.reflow(sheet, story);
        let count = layout.pages.len();
        let start = layout.index;
        let end = (start + layout.step()).min(count);
        let mut row = widget::Row::new().spacing(GUTTER).height(Length::Fill);
        for (offset, page) in layout.pages[start..end].iter().enumerate() {
            let mut body = widget::Column::new().width(Length::Fill).spacing(GAP);
            for chunk in &page.chunks {
                match chunk {
                    PageChunk::Text { style, text, links } => {
                        body = body.push(sheet.typeface.paragraph(*style, text.clone(), links));
                    }
                    PageChunk::Image { url, alt } => {
                        if let Some(image) =
                            picture(images, url, alt, Length::Fixed(sheet.image_height() as f32))
                        {
                            body = body.push(image);
                        }
                    }
                }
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
            .class(theme::Container::Primary);
            row = row.push(paper);
        }
        let sheets = widget::container(row)
            .padding([0, outer])
            .center_x(Length::Fill)
            .height(Length::Fill);
        let content = mouse_area(sheets).on_scroll(Msg::Wheel);
        let label = if end > start + 1 {
            format!("Pages {}–{} of {count}", start + 1, end)
        } else {
            format!("Page {} of {count}", start + 1)
        };
        let nav = widget::Row::new()
            .align_y(Alignment::Center)
            .spacing(16)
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
        let heading = if size.width < 480. {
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
            .push(widget::container(nav).center_x(Length::Fill).center_y(48))
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn double_page_turns_stop_at_the_last_odd_page() {
        let mut layout = Layout {
            sheet: Some(Sheet {
                width: 600,
                height: 720,
                spread: true,
                typeface: Typeface {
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
        };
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
