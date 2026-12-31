// SPDX-License-Identifier: MPL-2.0
//! The preview borrows a row from the current result set. Only following
//! the link can open the story or change its read state.
use super::*;
use cosmic::iced::advanced::text::{Ellipsize, EllipsizeHeightLimit};
use feedlizard_storage::ArticleListItem;

#[derive(Clone, Copy, Debug)]
pub enum UpNext<'a> {
    Story(&'a ArticleListItem),
    Older,
    Loading,
    End,
}

pub(super) fn finished_reading(accent: cosmic::iced::Color) -> Element<'static, Msg> {
    let check = widget::icon(crate::symbols::symbol("finished-symbolic"))
        .size(17)
        .class(theme::Svg::custom(move |_| {
            cosmic::iced::widget::svg::Style {
                color: Some(accent),
            }
        }));
    widget::Row::new()
        .align_y(Alignment::Center)
        .spacing(6)
        .push(check)
        .push(text::caption_heading("Finished reading").class(theme::Text::Color(accent)))
        .into()
}

fn limit(lines: usize) -> Ellipsize {
    Ellipsize::End(EllipsizeHeightLimit::Lines(lines))
}

impl<'a> UpNext<'a> {
    fn action(self, article: &FullArticle) -> Option<Msg> {
        let target = match self {
            Self::Story(item) => Some(item.stable_id.clone()),
            Self::Older => None,
            Self::Loading | Self::End => return None,
        };
        Some(Msg::Follow {
            from: article.stable_id.clone(),
            target,
        })
    }

    fn title(self) -> &'a str {
        match self {
            Self::Story(item) => &item.title,
            Self::Older => "Continue to the next story",
            Self::Loading => "Loading older stories…",
            Self::End => "End of list",
        }
    }

    fn source(self) -> String {
        let Self::Story(item) = self else {
            return "Up next".to_owned();
        };
        let label = match item.resume {
            Some(point) if (1..100).contains(&point.percent) => {
                format!("Resume at {}%", point.percent)
            }
            _ => "Up next".to_owned(),
        };
        format!("{label}   ·   {}", item.feed_name)
    }

    pub(super) fn card(self, article: &FullArticle, style: ReaderStyle) -> Element<'a, Msg> {
        if matches!(self, Self::End | Self::Loading) {
            return widget::container(text::caption_heading(self.title()))
                .center_x(Length::Fill)
                .padding(8)
                .into();
        }
        let accent = style.link();
        let lines = widget::Column::new()
            .spacing(5)
            .width(Length::Fill)
            .push(
                text::caption_heading(self.source())
                    .class(theme::Text::Color(accent))
                    .ellipsize(limit(1)),
            )
            .push(
                text::heading(self.title())
                    .size(17)
                    .wrapping(Wrapping::WordOrGlyph)
                    .ellipsize(limit(2)),
            );
        let row = widget::Row::new()
            .spacing(16)
            .align_y(Alignment::Center)
            .push(lines)
            .push(icon::from_name("go-next-symbolic").size(20));
        let card = button::custom(row)
            .name(format!("{}   ·   {}", self.source(), self.title()))
            .description("Open next story (J)")
            .width(Length::Fill)
            .padding([15, 18])
            .class(theme::Button::ListItem([12.; 4]))
            .on_press_maybe(self.action(article));
        widget::container(card)
            .width(Length::Fill)
            .class(theme::Container::custom(move |_| {
                let tint = |a| cosmic::iced::Color { a, ..accent };
                cosmic::iced::widget::container::Style {
                    background: Some(tint(0.07).into()),
                    border: cosmic::iced::Border::default()
                        .rounded(12)
                        .width(1)
                        .color(tint(0.16)),
                    ..Default::default()
                }
            }))
            .into()
    }

    pub(super) fn footer(self, article: &FullArticle, wide: bool) -> Element<'a, Msg> {
        if matches!(self, Self::End | Self::Loading) {
            let label = if matches!(self, Self::Loading) && !wide {
                "Loading…"
            } else {
                self.title()
            };
            return widget::container(text::caption(label))
                .align_right(Length::Fill)
                .into();
        }
        if !wide {
            return widget::container(
                button::text("Next story")
                    .trailing_icon(icon::from_name("go-next-symbolic"))
                    .tooltip(self.title())
                    .padding([0, 6])
                    .on_press_maybe(self.action(article)),
            )
            .align_right(Length::Fill)
            .into();
        }
        let lines = widget::Column::new()
            .width(Length::Fill)
            .push(
                text::caption_heading(self.source())
                    .class(theme::Text::Accent)
                    .ellipsize(limit(1)),
            )
            .push(text::body(self.title()).ellipsize(limit(1)));
        let row = widget::Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(lines)
            .push(icon::from_name("go-next-symbolic").size(16));
        let button = button::custom(row)
            .name(format!("{}   ·   {}", self.source(), self.title()))
            .description("Open next story (J)")
            .padding([3, 8])
            .class(theme::Button::ListItem([8.; 4]))
            .width(Length::Fill)
            .on_press_maybe(self.action(article));
        let title = widget::container(text::body(self.title()).wrapping(Wrapping::WordOrGlyph))
            .max_width(320.);
        widget::tooltip(button, title, widget::tooltip::Position::Top).into()
    }
}
