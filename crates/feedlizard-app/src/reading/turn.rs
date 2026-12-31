// SPDX-License-Identifier: MPL-2.0
//! The live page widgets give way to a temporary layer during a turn.
//! Only a committed turn writes a reading position.
use super::*;
use cosmic::iced::{
    Event, Point, Rectangle,
    advanced::{
        self, Clipboard, Layout, Renderer as _, Shell, Widget,
        image::Renderer as _,
        layout,
        renderer::Headless as _,
        text::Renderer as _,
        widget::{Tree, tree},
    },
    mouse, touch, window,
};
use feedlizard_image::turn::Sheets;
use std::time::{Duration, Instant};

#[derive(Clone)]
pub(super) struct Flight {
    pub id: widget::Id,
    pub from: usize,
    pub to: usize,
    pub corner: f32,
    // None while dragging, then (fraction at release, commit).
    pub settle: Option<(f32, bool)>,
}

// Preserve the visible fold when another key reverses a turn in progress.
struct Frame {
    pair: [usize; 2],
    corner: f32,
    t: f32,
    image: Handle,
}

impl Frame {
    fn reversal(&self, flight: &Flight) -> Option<(f32, f32)> {
        if flight.settle != Some((0., true)) || self.pair != [flight.to, flight.from] {
            return None;
        }
        let progress = if flight.from < flight.to {
            self.t
        } else {
            1. - self.t
        };
        Some((progress, self.corner))
    }
}

struct Drag {
    pointer: Option<touch::Finger>,
    origin: Point,
    forward: bool,
    active: bool,
    progress: f32,
}

// Wait for layout to settle. Prepare one spread per idle redraw, never a
// whole article. Keep the two neighbors available even after a long read.
const IDLE: Duration = Duration::from_millis(210);
const INTERVAL: Duration = Duration::from_millis(90);
const FRAME_LEAD: Duration = Duration::from_millis(12);

// The first swap from live paragraphs to a composited sheet can cost
// several refreshes. Do not let that stall teleport the fold across the
// page. Normal frames keep real time, and a suspended window finishes.
#[derive(Clone, Copy, Default)]
struct Clock {
    first: Option<Instant>,
    last: Option<Instant>,
    elapsed: Duration,
}

impl Clock {
    fn tick(mut self, now: Instant) -> Self {
        let first = *self.first.get_or_insert(now);
        let age = now.saturating_duration_since(first);
        self.elapsed = match self.last {
            None => FRAME_LEAD,
            Some(_) if age >= Duration::from_millis(750) => age,
            Some(last) => {
                let limit = if self.elapsed == FRAME_LEAD { 16 } else { 25 };
                self.elapsed
                    + now
                        .saturating_duration_since(last)
                        .min(Duration::from_millis(limit))
            }
        };
        self.last = Some(now);
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Appearance {
    size: Size,
    style: advanced::renderer::Style,
    colors: [cosmic::iced::Color; 4],
}

#[derive(Default)]
struct Snapshots {
    appearance: Option<Appearance>,
    pages: Vec<(usize, Vec<u8>)>,
}

impl Snapshots {
    fn get(&self, index: usize) -> Option<&[u8]> {
        self.pages
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, p)| p.as_slice())
    }

    fn prepare(
        &mut self,
        appearance: Appearance,
        requested: &[usize],
        limit: usize,
        mut capture: impl FnMut(usize) -> Vec<u8>,
    ) {
        if self.appearance != Some(appearance) {
            self.pages.clear();
            self.appearance = Some(appearance);
        }
        self.pages.retain(|(i, _)| requested.contains(i));
        let mut remaining = limit;
        for (slot, &index) in requested.iter().enumerate() {
            if remaining == 0 {
                break;
            }
            if self.get(index).is_none() {
                self.pages.push((index, capture(slot)));
                remaining -= 1;
            }
        }
    }
}

#[derive(Default)]
struct State {
    edition: Option<widget::Id>,
    index: usize,
    prepare_at: Option<Instant>,
    prepare: Cell<bool>,
    id: Option<widget::Id>,
    drag: Option<Drag>,
    clock: Cell<Clock>,
    sheets: RefCell<Snapshots>,
    last_frame: RefCell<Option<Frame>>,
    reversal: Option<(f32, f32)>,
}

pub(super) struct Edges {
    pub edition: Option<widget::Id>,
    pub index: usize,
    pub step: usize,
    pub spread: bool,
    pub width: f32,
    pub visible: f32,
    pub margin: f32,
    pub enabled: [bool; 2],
}

pub(super) struct Surface<'a> {
    mode: PageTurn,
    flight: Option<Flight>,
    indices: Vec<usize>,
    pages: RefCell<Vec<Element<'a, Msg>>>,
    edges: Edges,
}

impl<'a> Surface<'a> {
    pub fn new(
        mode: PageTurn,
        flight: Option<Flight>,
        sheets: impl Fn(usize) -> Element<'a, Msg>,
        mut edges: Edges,
    ) -> Self {
        if mode == PageTurn::Instant {
            edges.edition = None;
        }
        let mut indices = Vec::new();
        if mode != PageTurn::Instant {
            if let Some(f) = &flight {
                indices = vec![f.from.min(f.to), f.from.max(f.to)];
            } else if edges.edition.is_some() {
                indices.push(edges.index);
                if edges.enabled[1] {
                    indices.push(edges.index + edges.step);
                }
                if edges.enabled[0] {
                    indices.push(edges.index.saturating_sub(edges.step));
                }
            }
        }
        let pages = indices.iter().copied().map(sheets).collect();
        Self {
            mode,
            flight,
            indices,
            pages: RefCell::new(pages),
            edges,
        }
    }

    fn idle(&self) -> Option<Instant> {
        (self.flight.is_none() && !self.indices.is_empty()).then(|| Instant::now() + IDLE)
    }

    fn edge(&self, bounds: Rectangle, p: Point, touch: bool) -> Option<bool> {
        let dx = p.x - bounds.center_x();
        let inset = self.edges.visible * 0.5 - dx.abs();
        let right = dx > 0.;
        // Stay in the paper margin for a mouse. A fingertip gets a wider
        // target on narrow tablets, without taking over the body of the page.
        let hit = self.edges.margin.clamp(if touch { 24. } else { 0. }, 32.);
        (bounds.contains(p) && self.edges.enabled[right as usize] && (-12. ..=hit).contains(&inset))
            .then_some(right)
    }

    fn progress(&self, state: &State, elapsed: Duration) -> (f32, bool) {
        let Some((from, commit)) = self.flight.as_ref().and_then(|f| f.settle) else {
            return (state.drag.as_ref().map_or(0., |d| d.progress), false);
        };
        let from = state.reversal.map_or(from, |(at, _)| at);
        let seconds = if self.mode == PageTurn::Realistic {
            0.46
        } else {
            0.22
        };
        let distance = if commit { 1. - from } else { -from };
        let elapsed = elapsed.as_secs_f32();
        let t = (elapsed / (seconds * distance.abs().sqrt()).max(0.075)).min(1.);
        // A released sheet is already moving. Give it a nonzero initial
        // speed, then decelerate to rest. A key press starts from rest.
        let moving = from > 0. && state.reversal.is_none();
        let ease = if moving {
            t * (1. + t * (1. - t))
        } else {
            t * t * (3. - 2. * t)
        };
        (from + distance * ease, t >= 1.)
    }
}

impl Widget<Msg, cosmic::Theme, cosmic::Renderer> for Surface<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(State {
            edition: self.edges.edition.clone(),
            index: self.edges.index,
            id: self.flight.as_ref().map(|f| f.id.clone()),
            prepare_at: self.idle(),
            ..State::default()
        })
    }
    fn diff(&mut self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        let id = self.flight.as_ref().map(|f| f.id.clone());
        if state.edition != self.edges.edition || state.id != id {
            // Snapshot indices are local to this reflow of this story.
            // Find highlights change independently and cannot be prefetched.
            let reusable = state.edition == self.edges.edition
                && self.edges.edition.is_some()
                && self.mode != PageTurn::Instant;
            let reversal = if reusable && let Some(flight) = &self.flight {
                state
                    .last_frame
                    .get_mut()
                    .as_ref()
                    .and_then(|frame| frame.reversal(flight))
            } else {
                None
            };
            let sheets = if reusable {
                state.sheets.take()
            } else {
                Snapshots::default()
            };
            *state = State {
                edition: self.edges.edition.clone(),
                index: self.edges.index,
                id,
                prepare_at: self.idle(),
                sheets: sheets.into(),
                reversal,
                ..State::default()
            };
        } else if state.index != self.edges.index {
            state.index = self.edges.index;
            state.drag = None;
            state.prepare_at = self.idle();
        }
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }
    fn layout(
        &mut self,
        _: &mut Tree,
        _: &cosmic::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &cosmic::Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<State>();
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            if let Some(f) = &self.flight {
                if f.settle.is_some() {
                    if self.progress(state, state.clock.get().tick(*now).elapsed).1 {
                        shell.publish(Msg::TurnFinished(f.id.clone()));
                    } else {
                        shell.request_redraw();
                    }
                } else if state.drag.is_none() {
                    // The surface was unmounted during a drag.
                    shell.publish(Msg::ReleasePage(f.id.clone(), None));
                }
            } else if let Some(at) = state.prepare_at {
                if state.drag.is_some() {
                    state.prepare_at = None;
                } else if *now >= at {
                    // The next redraw does the work with the actual theme,
                    // bounds and viewport. Never wake up once both sides fit.
                    let missing = self
                        .indices
                        .iter()
                        .filter(|&&i| state.sheets.get_mut().get(i).is_none())
                        .count();
                    state.prepare.set(missing > 0);
                    state.prepare_at = (missing > 1).then_some(*now + INTERVAL);
                }
                if let Some(at) = state.prepare_at {
                    shell.request_redraw_at(at);
                }
            }
            return;
        }
        let press = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                cursor.position().map(|p| (None, p))
            }
            Event::Touch(touch::Event::FingerPressed { id, position }) => {
                Some((Some(*id), *position))
            }
            _ => None,
        };
        if state.drag.is_none()
            && let Some((pointer, origin)) = press
            && let Some(forward) = self.edge(bounds, origin, pointer.is_some())
        {
            // Wait for horizontal intent. An edge tap or vertical gesture
            // must not unmount the live page or rasterize a pair of spreads.
            state.drag = Some(Drag {
                pointer,
                origin,
                forward,
                active: false,
                progress: 0.,
            });
            shell.capture_event();
            return;
        }
        let Some(drag) = &mut state.drag else {
            return;
        };
        let (p, release) = match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) if drag.pointer.is_none() => {
                (*position, false)
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if drag.pointer.is_none() =>
            {
                (cursor.position().unwrap_or(drag.origin), true)
            }
            Event::Touch(touch::Event::FingerMoved { id, position })
                if drag.pointer == Some(*id) =>
            {
                (*position, false)
            }
            Event::Touch(touch::Event::FingerLifted { id, position })
                if drag.pointer == Some(*id) =>
            {
                (*position, true)
            }
            Event::Touch(touch::Event::FingerLost { id, .. }) if drag.pointer != Some(*id) => {
                return;
            }
            Event::Mouse(mouse::Event::CursorLeft) if drag.pointer.is_some() => return,
            Event::Window(window::Event::Unfocused)
            | Event::Touch(touch::Event::FingerLost { .. })
            | Event::Mouse(mouse::Event::CursorLeft) => {
                if !drag.active
                    && let Some(at) = self.idle()
                {
                    state.prepare_at = Some(at);
                    shell.request_redraw_at(at);
                }
                if drag.active
                    && let Some(id) = &state.id
                {
                    shell.publish(Msg::ReleasePage(id.clone(), None));
                }
                state.drag = None;
                return;
            }
            _ => return,
        };
        shell.capture_event();
        let travel = if drag.forward {
            drag.origin.x - p.x
        } else {
            p.x - drag.origin.x
        };
        let vertical = (p.y - drag.origin.y).abs();
        if !drag.active {
            let slop = if drag.pointer.is_some() { 9. } else { 4. };
            if (vertical >= slop && vertical >= travel.abs()) || (release && travel < slop) {
                state.drag = None;
                if let Some(at) = self.idle() {
                    state.prepare_at = Some(at);
                    shell.request_redraw_at(at);
                }
                return;
            }
            if travel < slop {
                return;
            }
            let id = widget::Id::unique();
            let corner = if drag.origin.y < bounds.center_y() {
                -1.
            } else {
                1.
            };
            drag.active = true;
            state.id = Some(id.clone());
            state.clock.set(Clock::default());
            state.reversal = None;
            state.prepare_at = None;
            state.last_frame.get_mut().take();
            shell.publish(Msg::GrabPage(id, drag.forward, corner));
        }
        let progress = (travel / self.edges.visible).clamp(0., 1.);
        if progress != drag.progress && self.mode != PageTurn::Instant {
            shell.request_redraw();
        }
        drag.progress = progress;
        if release && let Some(id) = &state.id {
            // Do not require reaching across a wide tablet to advance.
            let threshold = if drag.pointer.is_some() {
                (self.edges.visible * 0.3).min(96.)
            } else {
                self.edges.visible * 0.3
            };
            let commit = travel >= threshold && travel > vertical;
            shell.publish(Msg::ReleasePage(id.clone(), Some((progress, commit))));
            state.drag = None;
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &cosmic::Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<State>().drag.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor
            .position()
            .and_then(|p| self.edge(layout.bounds(), p, false))
            .is_some()
        {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut cosmic::Renderer,
        theme: &cosmic::Theme,
        style: &advanced::renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        if self.indices.is_empty() || (self.flight.is_none() && !state.prepare.replace(false)) {
            return;
        }
        let bounds = layout.bounds();
        let width = self.edges.width.min(bounds.width);
        let rect = Rectangle {
            x: bounds.center_x() - width * 0.5,
            width,
            ..bounds
        };
        let Some(clip) = rect.intersection(viewport) else {
            return;
        };
        let size = rect.size();
        // Bound memory on unusually tall or high resolution monitors.
        let scale = (1_600_000. / (width * size.height)).sqrt().min(1.);
        let raster = Size::new(
            (width * scale).round().max(2.) as u32,
            (size.height * scale).round().max(1.) as u32,
        );
        let appearance = Appearance {
            size,
            style: *style,
            colors: [
                theme.current_container().base.into(),
                theme.cosmic().primary(theme.transparent).base.into(),
                theme.cosmic().primary(theme.transparent).on.into(),
                theme.cosmic().accent_text_color().into(),
            ],
        };
        let mut cache = state.sheets.borrow_mut();
        if cache.appearance != Some(appearance) {
            state.last_frame.borrow_mut().take();
        }
        let mut renderer_cache = None;
        let page_bounds = Rectangle::with_size(size);
        let mut pages = self.pages.borrow_mut();
        cache.prepare(
            appearance,
            &self.indices,
            if self.flight.is_some() { 2 } else { 1 },
            |slot| {
                let page = &mut pages[slot];
                let offscreen = renderer_cache.get_or_insert_with(|| {
                    cosmic::Renderer::new(renderer.default_font(), renderer.default_size())
                });
                let mut tree = Tree::new(&*page);
                let node = page.as_widget_mut().layout(
                    &mut tree,
                    offscreen,
                    &layout::Limits::new(size, size),
                );
                offscreen.reset(page_bounds);
                page.as_widget().draw(
                    &tree,
                    offscreen,
                    theme,
                    style,
                    Layout::new(&node),
                    mouse::Cursor::Unavailable,
                    &page_bounds,
                );
                offscreen.screenshot(raster, scale, appearance.colors[0])
            },
        );
        let Some(f) = &self.flight else { return };
        let [first, second] = [f.from.min(f.to), f.from.max(f.to)];
        if let (Some(a), Some(b)) = (cache.get(first), cache.get(second))
            && let Some(sheets) = Sheets::new(raster.width as usize, a, b, self.edges.spread)
        {
            if f.settle.is_some() {
                state.clock.set(state.clock.get().tick(Instant::now()));
            }
            let (progress, _) = self.progress(state, state.clock.get().elapsed);
            let t = if f.to > f.from {
                progress
            } else {
                1. - progress
            };
            // A stationary finger, counter animation or hover elsewhere
            // should not allocate or upload a new copy of the same frame.
            let mut last = state.last_frame.borrow_mut();
            let image = match last.as_ref() {
                Some(frame) if frame.t == t => frame.image.clone(),
                _ => {
                    let corner = state.reversal.map_or(f.corner, |(_, corner)| corner);
                    let frame = sheets.frame(t, self.mode == PageTurn::Realistic, corner);
                    let image = Handle::from_rgba(raster.width, raster.height, frame);
                    *last = Some(Frame {
                        pair: [f.from, f.to],
                        corner,
                        t,
                        image: image.clone(),
                    });
                    image
                }
            };
            renderer.draw_image(
                advanced::image::Image::new(image)
                    .filter_method(advanced::image::FilterMethod::Nearest),
                rect,
                clip,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use touch::Event::*;

    #[test]
    fn a_slow_swap_cannot_consume_the_curl_or_replay_after_resume() {
        let start = Instant::now();
        let clock = Clock::default().tick(start);
        assert_eq!(clock.elapsed, FRAME_LEAD);
        let after_swap = clock.tick(start + Duration::from_millis(164));
        assert_eq!(after_swap.elapsed, FRAME_LEAD + Duration::from_millis(16));
        let normal = after_swap.tick(start + Duration::from_millis(178));
        assert_eq!(
            normal.elapsed,
            after_swap.elapsed + Duration::from_millis(14)
        );
        let missed = normal.tick(start + Duration::from_millis(250));
        assert_eq!(missed.elapsed, normal.elapsed + Duration::from_millis(25));
        assert!(missed.tick(start + Duration::from_secs(2)).elapsed >= Duration::from_secs(1));
    }

    #[test]
    fn a_reversal_continues_from_the_last_visible_angle_only_on_the_same_pair() {
        for (from, to) in [(0, 2), (2, 0)] {
            let frame = Frame {
                pair: [from, to],
                t: 0.35,
                corner: -1.,
                image: Handle::from_rgba(1, 1, vec![255; 4]),
            };
            let mut back = Flight {
                id: widget::Id::unique(),
                from: to,
                to: from,
                corner: 0.85,
                settle: Some((0., true)),
            };
            let expected = if from == 0 { 0.65 } else { 0.35 };
            assert_eq!(frame.reversal(&back), Some((expected, -1.)));
            back.to = 4;
            assert!(frame.reversal(&back).is_none());
            back.to = from;
            back.settle = None;
            assert!(frame.reversal(&back).is_none());
        }
    }

    #[test]
    fn idle_preparation_stays_in_bounds_and_respects_find_and_reduced_motion() {
        for (index, enabled, expected) in [
            (0, [false, true], vec![0, 2]),
            (2, [true, true], vec![2, 4, 0]),
            (4, [true, false], vec![4, 2]),
        ] {
            for (mode, search) in [
                (PageTurn::Lightweight, false),
                (PageTurn::Instant, false),
                (PageTurn::Realistic, true),
            ] {
                let surface = Surface::new(
                    mode,
                    None,
                    |_| cosmic::iced::widget::Space::new().into(),
                    Edges {
                        edition: (!search).then(widget::Id::unique),
                        index,
                        step: 2,
                        spread: true,
                        width: 1120.,
                        visible: 1120.,
                        margin: 16.,
                        enabled,
                    },
                );
                if mode == PageTurn::Instant || search {
                    assert!(surface.indices.is_empty());
                    assert!(surface.idle().is_none());
                } else {
                    assert_eq!(surface.indices, expected);
                    assert!(surface.idle().is_some());
                }
            }
        }
    }

    #[test]
    fn only_capture_missing_sheets_and_never_reuse_an_old_palette() {
        let appearance = Appearance {
            size: Size::new(2., 1.),
            style: advanced::renderer::Style::default(),
            colors: [cosmic::iced::Color::BLACK; 4],
        };
        let mut cache = Snapshots::default();
        let mut captures = Vec::new();
        let mut update = |appearance, indices: &[usize], limit| {
            cache.prepare(appearance, indices, limit, |slot| {
                let i = indices[slot];
                captures.push(i);
                vec![i as u8; 8]
            });
            assert!(cache.pages.len() <= 3);
        };
        update(appearance, &[0, 1], 1);
        update(appearance, &[0, 1], 1);
        update(appearance, &[0, 1], 2);
        update(appearance, &[1, 2, 0], 1);
        update(appearance, &[1, 2], 2);
        update(appearance, &[1, 2], 2);
        update(appearance, &[0, 1], 2);
        let light = Appearance {
            colors: [cosmic::iced::Color::WHITE; 4],
            ..appearance
        };
        update(light, &[0, 1], 2);
        assert_eq!(captures, [0, 1, 2, 0, 0, 1]);
        assert_eq!(cache.get(1), Some([1; 8].as_slice()));
        assert!(cache.get(2).is_none());
    }

    #[test]
    fn tablet_edges_track_only_the_finger_that_began_the_turn() {
        let size = Size::new(1280., 800.);
        let bounds = Rectangle::with_size(size);
        let node = layout::Node::new(size);
        let renderer = cosmic::Renderer::new(Font::DEFAULT, 14.into());
        let mut surface = Surface::new(
            PageTurn::Lightweight,
            None,
            |_| unreachable!(),
            Edges {
                edition: None,
                index: 0,
                step: 2,
                spread: true,
                width: size.width,
                visible: size.width,
                margin: 16.,
                enabled: [true, true],
            },
        );
        let mut tree = Tree::empty();
        tree.state = surface.state();
        let mut send = |e| {
            let mut messages = Vec::new();
            surface.update(
                &mut tree,
                &Event::Touch(e),
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &renderer,
                &mut advanced::clipboard::Null,
                &mut Shell::new(&mut messages),
                &bounds,
            );
            messages.pop()
        };
        let id = touch::Finger(7);
        let position = Point::new(1259., 680.);
        assert!(
            send(FingerPressed {
                id,
                position: bounds.center()
            })
            .is_none()
        );
        // Taps, small tremors, and vertical swipes must not start a turn.
        assert!(send(FingerPressed { id, position }).is_none());
        assert!(send(FingerLifted { id, position }).is_none());
        assert!(send(FingerPressed { id, position }).is_none());
        assert!(
            send(FingerMoved {
                id,
                position: Point::new(1253., 679.)
            })
            .is_none()
        );
        assert!(
            send(FingerMoved {
                id,
                position: Point::new(1200., 500.)
            })
            .is_none()
        );
        assert!(
            send(FingerLifted {
                id,
                position: Point::new(820., 500.)
            })
            .is_none()
        );

        assert!(send(FingerPressed { id, position }).is_none());
        let Some(Msg::GrabPage(first, true, _)) = send(FingerMoved {
            id,
            position: Point::new(848., 650.),
        }) else {
            panic!()
        };
        assert!(
            send(FingerLost {
                id: touch::Finger(8),
                position
            })
            .is_none()
        );
        let Some(Msg::ReleasePage(release, Some((_, true)))) = send(FingerLifted {
            id,
            position: Point::new(1151., 670.),
        }) else {
            panic!()
        };
        assert_eq!(first, release);
        assert!(send(FingerPressed { id, position }).is_none());
        assert!(matches!(
            send(FingerMoved {
                id,
                position: Point::new(1130., 670.)
            }),
            Some(Msg::GrabPage(_, true, _))
        ));
        assert!(matches!(
            send(FingerLifted {
                id,
                position: Point::new(1120., 360.)
            }),
            Some(Msg::ReleasePage(_, Some((_, false))))
        ));
        assert!(
            send(FingerPressed {
                id,
                position: Point::new(6., 60.)
            })
            .is_none()
        );
        assert!(matches!(
            send(FingerMoved {
                id,
                position: Point::new(60., 60.)
            }),
            Some(Msg::GrabPage(_, false, _))
        ));
        assert!(matches!(
            send(FingerLost { id, position }),
            Some(Msg::ReleasePage(_, None))
        ));
    }
}
