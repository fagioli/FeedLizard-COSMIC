// SPDX-License-Identifier: MPL-2.0
//! One outline, with document block targets for Scroll and text offsets for Pages.
use super::*;
use crate::reveal;
use cosmic::iced::Task;

#[derive(Debug)]
pub(super) struct Section {
    pub block: usize,
    pub offset: usize,
    pub level: u8,
    pub title: String,
}

impl Reading {
    pub fn selected_section(&self) -> Option<usize> {
        self.contents
    }

    pub(super) fn has_contents(&self) -> bool {
        self.story().is_some_and(|s| s.sections.len() > 1)
    }

    pub(super) fn open_contents(&mut self) -> Effect {
        let Some(story) = self.story().filter(|s| s.sections.len() > 1) else {
            return Effect::None;
        };
        let end = if self.paged {
            let offset = self.pages.borrow().current_anchor();
            story.sections.partition_point(|s| s.offset <= offset)
        } else {
            let block = self.scroll.current_block();
            story.sections.partition_point(|s| s.block <= block)
        };
        self.tools = false;
        self.select_section(end.saturating_sub(1))
    }

    pub(super) fn select_section(&mut self, index: usize) -> Effect {
        if !self.story().is_some_and(|s| index < s.sections.len()) {
            return Effect::None;
        }
        self.contents = Some(index);
        Effect::RevealSection(index)
    }

    pub(super) fn dismiss_contents(&mut self) -> Effect {
        self.contents = None;
        self.focus_activity();
        if self.paged {
            return Effect::None;
        }
        // Recreate the scroll widget at the original paragraph, even if
        // the outline was resized. Discard outstanding viewport events.
        let anchor = self.scroll.saved_anchor();
        self.scroll = scroll::Tracker::default();
        self.scroll.restore(anchor);
        Effect::ScrollTo(self.progress)
    }

    pub(super) fn choose_section(&mut self, index: usize) -> Effect {
        let Some(section) = self.story().and_then(|s| s.sections.get(index)) else {
            return Effect::None;
        };
        let (offset, block) = (section.offset, section.block);
        self.contents = None;
        self.focus_activity();
        if self.paged {
            self.pages.get_mut().jump(offset);
            Effect::None
        } else {
            self.scroll.jump_to(block);
            Effect::LocateHeading
        }
    }

    pub fn locate_heading(&self) -> Task<Msg> {
        let session = self.scroll.session();
        self.scroll
            .measure(true)
            .map(move |y| Msg::Progress(session.clone(), y))
    }

    pub(super) fn contents_button(&self, label: bool) -> Element<'static, Msg> {
        let icon = crate::symbols::symbol("view-list-symbolic");
        if label {
            button::text("Contents")
                .leading_icon(icon)
                .tooltip("Jump to a section (C)")
                .on_press(Msg::Contents)
                .into()
        } else {
            button::icon(icon)
                .name("Contents")
                .tooltip("Contents (C)")
                .on_press(Msg::Contents)
                .into()
        }
    }

    pub(super) fn contents_view<'a>(
        &self,
        story: &'a Story,
        selected: usize,
        pages: Option<&pages::Layout>,
    ) -> Element<'a, Msg> {
        let mut list = widget::Column::new()
            .width(Length::Fill)
            .spacing(4)
            .push(text::title2("Contents"))
            .push(text::body(story.sections[0].title.as_str()).wrapping(Wrapping::WordOrGlyph))
            .push(widget::space().height(14));
        let base = story
            .sections
            .iter()
            .skip(1)
            .map(|s| s.level)
            .min()
            .unwrap_or(2);
        for (i, section) in story.sections.iter().enumerate() {
            let title = if i == 0 {
                "Beginning"
            } else {
                section.title.as_str()
            };
            let indent = section.level.saturating_sub(base).min(2);
            let mut row = widget::Row::new()
                .align_y(Alignment::Center)
                .spacing(12)
                .push(text::caption_heading(format!("{:02}", i + 1)).class(theme::Text::Accent))
                .push(
                    widget::container(text::body(title).wrapping(Wrapping::WordOrGlyph))
                        .padding([0, u16::from(indent) * 12])
                        .width(Length::Fill),
                );
            if let Some(layout) = pages {
                row = row.push(text::caption(format!(
                    "p. {}",
                    layout.section_page(section.offset)
                )));
            }
            let entry = button::custom(row)
                .name(title)
                .width(Length::Fill)
                .padding([12, 14])
                .class(theme::Button::ListItem([10.; 4]))
                .selected(i == selected)
                .on_press(Msg::Jump(i));
            list = list.push(
                widget::container(entry)
                    .id(reveal::section_id(i))
                    .width(Length::Fill),
            );
        }
        widget::scrollable(
            widget::container(list.max_width(600))
                .padding(20)
                .center_x(Length::Fill),
        )
        .id("article-contents")
        .name("Article contents")
        .height(Length::Fill)
        .into()
    }
}
