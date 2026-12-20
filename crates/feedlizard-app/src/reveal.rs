// SPDX-License-Identifier: MPL-2.0
//! Keep keyboard selection visible without jumping on every keypress.
//! Headlines wrap to different heights, so use the rendered row bounds.
use super::Job;
use cosmic::iced::{
    Rectangle, Vector,
    advanced::widget::{
        Id, Operation, operate,
        operation::{Focusable, Scrollable},
    },
    widget::scrollable::AbsoluteOffset,
};

pub fn id(story: &str) -> Id {
    Id::new(format!("story-{story}"))
}

pub fn selection(story: &str) -> Job {
    operate(Reveal {
        target: Target::Story(id(story)),
        row: None,
    })
}
pub fn section_id(index: usize) -> Id {
    Id::new(format!("article-section-{index}"))
}
pub fn section(index: usize) -> Job {
    operate(Reveal {
        target: Target::Section(section_id(index)),
        row: None,
    })
}
pub fn dialog_focus() -> Job {
    operate(Reveal {
        target: Target::Dialog,
        row: None,
    })
}

enum Target {
    Story(Id),
    Section(Id),
    Dialog,
}

struct Reveal {
    target: Target,
    row: Option<Rectangle>,
}

fn offset(row: Rectangle, bounds: Rectangle, y: f32) -> Option<f32> {
    let top = row.y - bounds.y;
    let bottom = top + row.height;
    if top < y || row.height > bounds.height {
        Some(top.max(0.))
    } else if bottom > y + bounds.height {
        Some(bottom - bounds.height)
    } else {
        None
    }
}

fn dialog_list(id: Option<&Id>) -> bool {
    id == Some(&Id::new("discover-list"))
        || id == Some(&Id::new("dialog-scroll"))
        || id == Some(&Id::new("article-contents"))
}

impl<T> Operation<T> for Reveal {
    fn traverse(&mut self, op: &mut dyn FnMut(&mut dyn Operation<T>)) {
        op(self)
    }
    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if let Target::Story(story) | Target::Section(story) = &self.target
            && id == Some(story)
        {
            self.row = Some(bounds)
        }
    }
    fn focusable(&mut self, _: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if matches!(self.target, Target::Dialog) && state.is_focused() {
            self.row = Some(bounds.expand(3.));
        }
    }
    fn pre_operation(&mut self, id: Option<&Id>) {
        // The input above the list can also have focus. Only reveal descendants
        // visited between the scrollable's pre_operation and scrollable calls.
        if matches!(self.target, Target::Dialog) && dialog_list(id) {
            self.row = None;
        }
    }
    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _content: Rectangle,
        translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        let list = match self.target {
            Target::Story(_) => id == Some(&Id::new("stories")),
            Target::Section(_) => id == Some(&Id::new("article-contents")),
            Target::Dialog => dialog_list(id),
        };
        if list
            && let Some(row) = self.row
            && let Some(y) = offset(row, bounds, translation.y)
        {
            state.scroll_to(AbsoluteOffset {
                x: None,
                y: Some(y),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrapped_headlines_scroll_only_when_clipped() {
        let rect = |y, height| Rectangle {
            x: 0.,
            y,
            width: 340.,
            height,
        };
        let view = rect(84., 400.);
        assert_eq!(offset(rect(194., 97.), view, 110.), None);
        assert_eq!(offset(rect(174., 97.), view, 110.), Some(90.));
        assert_eq!(offset(rect(540., 135.), view, 110.), Some(191.));
        assert_eq!(offset(rect(202., 820.), view, 110.), Some(118.));
    }
}
