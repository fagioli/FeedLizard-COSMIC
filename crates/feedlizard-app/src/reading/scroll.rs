// SPDX-License-Identifier: MPL-2.0
//! Measure the article only when its geometry changes. Normal scrolling just
//! records the current offset. Keep stable document indices across late images.
use cosmic::iced::{
    Rectangle, Size, Task, Vector,
    advanced::widget::{Id, Operation, operate, operation::Scrollable},
    widget::scrollable::{AbsoluteOffset, Viewport},
};
use std::sync::{Arc, Mutex, Weak};

pub fn block_id(index: usize) -> Id {
    Id::new(format!("article-block-{index}"))
}

#[derive(Clone, Copy, Debug)]
struct Block {
    index: usize,
    top: f32,
    height: f32,
}

#[derive(Clone, Copy, Debug)]
enum Place {
    Start,
    End,
    Inside(usize, f32),
    Before(usize, f32),
}

impl Place {
    // Scroll anchors use the existing optional u32. The high half holds
    // the document block (at most 10,000 plus the header), the low half
    // a fraction of its height, or a pixel gap when the top bit is set.
    // At either endpoint the stored progress is already exact.
    const GAP: u32 = 1 << 31;
    fn encode(self) -> Option<u32> {
        let (index, detail) = match self {
            Self::Start | Self::End => return None,
            Self::Inside(index, fraction) => {
                (index, (fraction * 65536.).round().min(65535.) as u32)
            }
            Self::Before(index, gap) => (index, Self::GAP | u32::from((-gap).round() as u16)),
        };
        (index <= feedlizard_reader::MAX_BLOCKS).then_some((index as u32) << 16 | detail)
    }

    fn decode(value: u32) -> Option<Self> {
        let index = ((value & !Self::GAP) >> 16) as usize;
        if index > feedlizard_reader::MAX_BLOCKS {
            return None;
        }
        let detail = f32::from(value as u16);
        Some(if value & Self::GAP != 0 {
            Self::Before(index, -detail)
        } else {
            Self::Inside(index, detail / 65536.)
        })
    }

    fn capture(rows: &[Block], y: f32, end: f32) -> Option<Self> {
        if y <= 0.5 {
            return Some(Self::Start);
        }
        if y >= end - 0.5 {
            return Some(Self::End);
        }
        let row = rows.get(rows.partition_point(|row| row.top + row.height <= y))?;
        let offset = y - row.top;
        Some(if offset < 0. {
            Self::Before(row.index, offset)
        } else {
            Self::Inside(row.index, offset / row.height)
        })
    }

    fn offset(self, rows: &[Block], end: f32) -> Option<f32> {
        let find = |index| {
            rows.binary_search_by_key(&index, |row| row.index)
                .ok()
                .map(|i| rows[i])
        };
        let y = match self {
            Self::Start => 0.,
            Self::End => end,
            Self::Inside(index, fraction) => {
                let row = find(index)?;
                row.top + row.height * fraction
            }
            Self::Before(index, gap) => find(index)?.top + gap,
        };
        Some(y.clamp(0., end))
    }
}

// A sidebar animation may advance between the viewport event and the widget
// operation. Record the actual layout and its restored offset together, so the
// next resize never interprets an old pixel offset against newly wrapped text.
#[derive(Default)]
struct Layout {
    pending_match: Option<(usize, f32)>,
    following_match: bool,
    geometry: Option<(Size, Size)>,
    place: Option<Place>,
    y: f32,
    rows: Vec<Block>,
}

impl Layout {
    // A taller pane may temporarily clamp the offset to its bottom. Ignore
    // the resulting scroll notification until the reader actually moves.
    fn scrolled(&mut self, y: f32) {
        if (self.y - y).abs() > 0.5 {
            self.y = y;
            self.place = None;
            self.following_match = false;
        }
    }

    // A resize alone should never remove a story from Continue Reading.
    fn clamped(&self) -> bool {
        self.geometry.is_some_and(|(pane, body)| {
            self.y >= body.height - pane.height - 0.5
                && matches!(self.place, Some(Place::Inside(..) | Place::Before(..)))
        })
    }

    fn bookmark(&self) -> Option<Place> {
        self.place.or_else(|| {
            let (pane, body) = self.geometry?;
            Place::capture(&self.rows, self.y, body.height - pane.height)
        })
    }

    fn reflow(&mut self, pane: Size, body: Size, rows: Vec<Block>, current: f32) -> f32 {
        let end = (body.height - pane.height).max(0.);
        self.place = self.bookmark();
        self.y = self
            .place
            .and_then(|p| p.offset(&rows, end))
            .unwrap_or(current);
        if let Some((index, line)) = self.pending_match.take()
            && let Ok(i) = rows.binary_search_by_key(&index, |row| row.index)
        {
            self.following_match = true;
            let top = rows[i].top + line;
            let context = (pane.height / 3.).min(112.);
            if top < self.y + 8. || top + 44. > self.y + pane.height {
                self.y = (top - context).clamp(0., end);
            }
            self.place = Place::capture(&rows, self.y, end);
        }
        self.geometry = Some((pane, body));
        self.rows = rows;
        self.y
    }
}

#[derive(Default)]
pub(super) struct Tracker(Arc<Mutex<Layout>>);

// Both the viewport callback and the asynchronous measurement can outlive
// their document, even when the next story uses the same scrollable id.
#[derive(Clone, Debug)]
pub struct Session(Weak<Mutex<Layout>>);

impl Tracker {
    pub fn show_match(&mut self, block: usize, line: f32) {
        *self = Self::default();
        self.0.lock().unwrap().pending_match = Some((block, line));
    }

    pub fn page_anchor(&self, doc: &feedlizard_reader::Document) -> Option<usize> {
        let (index, fraction) = match self.0.lock().unwrap().bookmark()? {
            Place::Inside(index, fraction) => (index, fraction),
            Place::Before(index, _) => (index, 0.),
            Place::Start => return Some(0),
            Place::End => return None,
        };
        let length = |block: &feedlizard_reader::Block| {
            block
                .as_text()
                .map_or(1, |(_, text, _)| super::pages::text_length(text))
        };
        let len = length(doc.blocks.get(index)?);
        let start = doc.blocks[..index].iter().map(length).sum::<usize>();
        Some(start + ((fraction * len as f32) as usize).min(len.saturating_sub(1)))
    }

    pub fn from_page(doc: &feedlizard_reader::Document, offset: usize) -> Self {
        let mut tracker = Self::default();
        let mut left = offset;
        for (index, block) in doc.blocks.iter().enumerate() {
            let len = block
                .as_text()
                .map_or(1, |(_, text, _)| super::pages::text_length(text));
            if left < len {
                if left == 0
                    && !matches!(
                        block.as_text(),
                        Some((super::PageStyle::TableRow { .. }, ..))
                    )
                {
                    tracker.jump_to(index);
                } else {
                    tracker.0.lock().unwrap().place =
                        Some(Place::Inside(index, left as f32 / len as f32));
                }
                break;
            }
            left -= len;
        }
        tracker
    }

    pub fn current_block(&self) -> usize {
        match self.0.lock().unwrap().bookmark() {
            Some(Place::Inside(i, _) | Place::Before(i, _)) => i,
            Some(Place::End) => usize::MAX,
            _ => 0,
        }
    }

    // A heading can move while the outline is open (resize, zoom or a late
    // image). Measure the newly mounted article rather than using old pixels.
    pub fn jump_to(&mut self, block: usize) {
        *self = Self::default();
        self.0.lock().unwrap().place = Some(if block == 0 {
            Place::Start
        } else {
            Place::Before(block, -16.)
        });
    }

    pub fn saved_anchor(&self) -> Option<u32> {
        self.0.lock().unwrap().bookmark().and_then(Place::encode)
    }

    pub fn restore(&self, anchor: Option<u32>) {
        self.0.lock().unwrap().place = anchor.and_then(Place::decode);
    }

    pub fn session(&self) -> Session {
        Session(Arc::downgrade(&self.0))
    }

    pub fn owns(&self, session: &Session) -> bool {
        session.0.ptr_eq(&Arc::downgrade(&self.0))
    }

    pub fn changed(
        &self,
        viewport: Viewport,
        target: impl FnOnce() -> Option<(usize, f32)>,
    ) -> Option<Task<f32>> {
        let geometry = (viewport.bounds().size(), viewport.content_bounds().size());
        let mut layout = self.0.lock().unwrap();
        if layout.geometry == Some(geometry) {
            layout.scrolled(viewport.absolute_offset().y);
            return layout.clamped().then(Task::none);
        }
        // Recompute the line only during reflow. Scrolling by hand releases
        // the match so normal reading never snaps back to it.
        if layout.following_match {
            layout.pending_match = target();
            layout.following_match = layout.pending_match.is_some();
        }
        Some(self.measure(false))
    }

    pub fn measure(&self, explicit_jump: bool) -> Task<f32> {
        operate(Measure {
            layout: Arc::downgrade(&self.0),
            measured: Vec::new(),
            progress: None,
            explicit_jump,
        })
    }
}

struct Measure {
    // Discard pending measurements when the reader changes documents.
    layout: Weak<Mutex<Layout>>,
    measured: Vec<Block>,
    progress: Option<f32>,
    explicit_jump: bool,
}

impl Operation<f32> for Measure {
    fn traverse(&mut self, op: &mut dyn FnMut(&mut dyn Operation<f32>)) {
        op(self)
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if let Some(id) = id
            && let Some(index) = id
                .to_string()
                .strip_prefix("article-block-")
                .and_then(|s| s.parse().ok())
        {
            self.measured.push(Block {
                index,
                top: bounds.y,
                height: bounds.height,
            });
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        if id != Some(&Id::new("article")) || self.measured.is_empty() {
            return;
        }
        for row in &mut self.measured {
            row.top -= content.y;
        }
        let end = (content.height - bounds.height).max(0.);
        let Some(layout) = self.layout.upgrade() else {
            return;
        };
        let mut layout = layout.lock().unwrap();
        let y = layout.reflow(
            bounds.size(),
            content.size(),
            std::mem::take(&mut self.measured),
            translation.y,
        );
        if (y - translation.y).abs() > 0.5 {
            state.scroll_to(AbsoluteOffset {
                x: None,
                y: Some(y),
            });
        }
        if self.explicit_jump || !layout.clamped() {
            self.progress = Some(if end > 0. { y / end } else { 0. });
        }
    }

    fn finish(&self) -> cosmic::iced::advanced::widget::operation::Outcome<f32> {
        use cosmic::iced::advanced::widget::operation::Outcome;
        self.progress.map_or(Outcome::None, Outcome::Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(index: usize, top: f32, height: f32) -> Block {
        Block { index, top, height }
    }

    #[test]
    fn find_keeps_a_match_visible_on_resize_until_the_reader_scrolls() {
        let mut layout = Layout {
            pending_match: Some((1, 600.)),
            ..Layout::default()
        };
        let rows = vec![row(1, 100., 1100.)];
        let body = Size::new(650., 1200.);
        let pane = Size::new(650., 480.);
        assert_eq!(layout.reflow(pane, body, rows, 0.), 588.);
        assert!(layout.following_match);
        layout.pending_match = Some((1, 1900.));
        assert_eq!(
            layout.reflow(
                Size::new(320., 480.),
                Size::new(320., 2600.),
                vec![row(1, 100., 2500.)],
                588.
            ),
            1888.
        );
        layout.scrolled(1600.);
        assert!(!layout.following_match);
    }

    #[test]
    fn sidebar_animation_reflows_again_before_another_scroll_event() {
        let mut layout = Layout::default();
        let wide = Size::new(976., 620.);
        let body = Size::new(976., 3200.);
        let rows = vec![row(0, 18., 164.), row(2, 200., 400.)];
        assert_eq!(layout.reflow(wide, body, rows.clone(), 300.), 300.);
        // The sidebar has yet to collapse. The text briefly wraps into a sliver.
        assert_eq!(
            layout.reflow(
                Size::new(86., 660.),
                Size::new(86., 20000.),
                vec![row(0, 18., 764.), row(2, 800., 2000.)],
                300.
            ),
            1300.
        );
        assert_eq!(
            layout.reflow(
                Size::new(374., 660.),
                Size::new(374., 5000.),
                vec![row(0, 18., 264.), row(2, 300., 800.)],
                1300.
            ),
            500.
        );
        assert_eq!(layout.reflow(wide, body, rows, 500.), 300.);
    }

    #[test]
    fn temporary_clamping_does_not_turn_a_paragraph_into_the_end() {
        let mut layout = Layout::default();
        let rows = vec![row(0, 18., 82.), row(1, 118., 900.)];
        let body = Size::new(650., 1100.);
        let normal = Size::new(650., 400.);
        assert_eq!(layout.reflow(normal, body, rows.clone(), 568.), 568.);
        assert_eq!(
            layout.reflow(Size::new(650., 900.), body, rows.clone(), 568.),
            200.
        );
        layout.scrolled(200.);
        assert!(layout.clamped());
        assert_eq!(layout.reflow(normal, body, rows.clone(), 200.), 568.);
        assert!(!layout.clamped());
        layout.scrolled(400.);
        assert_eq!(layout.reflow(normal, body, rows, 400.), 400.);
    }

    #[test]
    fn a_fresh_view_restores_text_even_if_the_cover_is_now_available() {
        let pane = Size::new(650., 400.);
        let first = Tracker::default();
        first.0.lock().unwrap().reflow(
            pane,
            Size::new(650., 1100.),
            vec![row(0, 18., 64.), row(2, 100., 200.)],
            150.,
        );
        let second = Tracker::default();
        second.restore(first.saved_anchor());
        let offset = second.0.lock().unwrap().reflow(
            pane,
            Size::new(650., 1450.),
            vec![row(0, 18., 64.), row(1, 100., 332.), row(2, 450., 200.)],
            225.,
        );
        assert_eq!(offset, 500.);
        assert!(!second.owns(&first.session()));
    }

    #[test]
    fn scroll_anchors_distinguish_gaps_and_allow_old_positions() {
        let restore = |place: Place| place.encode().and_then(Place::decode);
        assert!(matches!(
            restore(Place::Before(10_000, -9.)),
            Some(Place::Before(10_000, -9.))
        ));
        assert!(matches!(
            restore(Place::Inside(0, 0.5)),
            Some(Place::Inside(0, 0.5))
        ));
        assert!(restore(Place::Start).is_none() && restore(Place::End).is_none());
        assert!(Place::decode(u32::MAX).is_none());
    }

    #[test]
    fn late_image_keeps_the_document_index_and_paragraph_spacing() {
        let initial = [row(0, 18., 64.), row(2, 100., 200.)];
        let loaded = [row(0, 18., 64.), row(1, 100., 282.), row(2, 400., 100.)];
        let restore = |y| {
            Place::capture(&initial, y, 800.)
                .unwrap()
                .offset(&loaded, 1200.)
        };
        assert_eq!(restore(0.), Some(0.));
        assert_eq!(restore(92.), Some(392.));
        assert_eq!(restore(200.), Some(450.));
        assert_eq!(restore(800.), Some(1200.));
        assert_eq!(Place::Inside(1, 0.5).offset(&initial, 800.), None);
        assert_eq!(Place::Inside(2, 0.5).offset(&initial, 120.), Some(120.));
    }
}
