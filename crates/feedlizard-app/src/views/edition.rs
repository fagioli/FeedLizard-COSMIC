// SPDX-License-Identifier: MPL-2.0
use super::*;
use iced::advanced::text::{Ellipsize, EllipsizeHeightLimit, Wrapping};
use iced::widget::Sensor;

// Leave the newest story in the lead. Group repeat sources by their most
// recent story, then keep individual headlines together, in time order.
// Group a page before appending it so loading more never moves read rows.
pub fn group_edition(items: &mut [ArticleListItem], first: bool) {
    let skip = usize::from(first && !items.is_empty());
    let mut groups = HashMap::new();
    for (i, item) in items[skip..].iter().enumerate() {
        groups
            .entry(item.feed_stable_id.clone())
            .or_insert((i, 0))
            .1 += 1;
    }
    items[skip..].sort_by_key(|i| {
        let (rank, count) = groups[&i.feed_stable_id];
        if count > 1 { rank } else { usize::MAX }
    });
}

fn limit(lines: usize) -> Ellipsize {
    Ellipsize::End(EllipsizeHeightLimit::Lines(lines))
}
fn display() -> iced::Font {
    iced::Font {
        weight: iced::font::Weight::Bold,
        ..reading::serif_font()
    }
}
fn time(words: usize) -> String {
    format!("{} min read", words.div_ceil(220).max(1))
}
fn count(n: usize) -> String {
    if n == 1 {
        "1 story".to_owned()
    } else {
        format!("{n} stories")
    }
}
impl FeedLizard {
    pub(super) fn edition_rows(&self, size: Size) -> widget::Column<'_, Message, cosmic::Theme> {
        let list = &self.library;
        list.grid_layout.set((1, false));
        let narrow = size.width < 640.;
        let pad = if narrow { 10. } else { 24. };
        let width = size.width - 2. * pad;
        let total: usize = list
            .items
            .iter()
            .map(|i| i.edition_words + i.title.split_whitespace().count())
            .sum();
        let info = if list.more.is_some() {
            format!(
                "{} loaded   ·   About {}",
                count(list.items.len()),
                time(total)
            )
        } else {
            format!("{}   ·   About {}", count(list.items.len()), time(total))
        };
        let date = list.day.strftime("%A, %B %-d").to_string();
        let mut top = widget::Row::new().align_y(Alignment::Center).push(
            text::caption_heading(date.to_uppercase())
                .class(theme::Text::Accent)
                .width(Fill),
        );
        if !narrow {
            top = top.push(text::caption(info.clone()));
        }
        let mut mast = widget::Column::new().spacing(6).push(top).push(
            widget::text("Morning Edition")
                .font(display())
                .size(if size.width < 410. {
                    26.
                } else if narrow {
                    33.
                } else {
                    43.
                })
                .line_height(1.15),
        );
        if narrow {
            mast = mast.push(text::caption(info));
        }
        let mut rows = widget::Column::new()
            .spacing(7)
            .width(Fill)
            .padding([4., pad])
            .push(widget::container(mast).width(Fill).padding([4, 10]))
            .push(widget::divider::horizontal::default());
        let Some((lead, rest)) = list.items.split_first() else {
            return rows;
        };
        rows = rows.push(self.edition_story(lead, width, true, false));
        let mut singles = false;
        for group in rest.chunk_by(|a, b| a.feed_stable_id == b.feed_stable_id) {
            let repeated = group.len() > 1;
            if repeated || !singles {
                let label = if repeated {
                    group[0].feed_name.as_str()
                } else if rest.len() == 1 {
                    "More to read"
                } else {
                    "More headlines"
                };
                let mut line = widget::Row::new()
                    .align_y(Alignment::Center)
                    .spacing(14)
                    .push(
                        widget::text(label)
                            .font(display())
                            .size(if narrow { 20. } else { 24. })
                            .ellipsize(limit(1))
                            .width(Fill),
                    );
                if repeated {
                    line = line
                        .push(text::caption_heading(count(group.len())).class(theme::Text::Accent));
                }
                rows = rows
                    .push(widget::space().height(4))
                    .push(widget::divider::horizontal::default())
                    .push(widget::container(line).padding([4, 10]));
            }
            singles = !repeated;
            for item in group {
                rows = rows.push(self.edition_story(item, width, false, repeated));
            }
        }
        rows.push(widget::space().height(12))
    }

    fn edition_story<'a>(
        &'a self,
        item: &'a ArticleListItem,
        width: f32,
        lead: bool,
        grouped: bool,
    ) -> Element<'a, Message> {
        let selected = self.library.selected.as_ref() == Some(&item.stable_id);
        let image = item
            .thumbnail_url
            .as_ref()
            .and_then(|url| self.media.thumbnails.get(url));
        let wide = width >= 630.;
        let side = wide || !lead;
        let height = if lead {
            (width * 0.29).clamp(164., 290.)
        } else if wide {
            94.
        } else {
            62.
        };
        let key = (
            &item.stable_id,
            (&item.title, &item.summary),
            &item.feed_name,
            item.is_unread,
            item.is_starred,
            item.resume,
            item.later,
            selected,
            width as u32,
            (lead, grouped, item.edition_words, item.published_at),
            image.map(|i| i.id()),
        );
        let story = widget::lazy(key, move |_| {
            let mut copy = widget::Column::new()
                .spacing(if lead { 11 } else { 6 })
                .width(Fill);
            let meta = if !grouped {
                Self::story_meta(item, true, false)
            } else {
                let when = item
                    .published_at
                    .or(item.updated_at)
                    .and_then(|s| Timestamp::from_second(s).ok())
                    .map(|ts| {
                        ts.to_zoned_datetime(TimeZone::system())
                            .strftime("%-I:%M %p")
                            .to_string()
                    })
                    .unwrap_or_default();
                let mark = if item.is_unread { "●  " } else { "" };
                let mut row = widget::Row::new()
                    .spacing(9)
                    .align_y(Alignment::Center)
                    .push(
                        text::caption_heading(format!("{mark}{when}")).class(theme::Text::Accent),
                    );
                if item.is_starred {
                    row = row.push(crate::symbols::symbol("starred-symbolic").icon().size(14));
                }
                if item.later.is_some() {
                    row = row.push(crate::symbols::symbol("saved-symbolic").icon().size(14));
                }
                if item.edition_words > 220 {
                    row = row.push(text::caption(time(item.edition_words)));
                }
                row
            };
            copy = copy.push(meta).push(
                widget::text(reading::headline(&item.title))
                    .size(if lead && wide {
                        30.
                    } else if lead {
                        24.
                    } else if wide {
                        20.
                    } else {
                        17.
                    })
                    .font(if lead {
                        display()
                    } else if item.is_unread {
                        font::semibold()
                    } else {
                        font::default()
                    })
                    .line_height(1.22)
                    .wrapping(Wrapping::WordOrGlyph),
            );
            if lead || wide {
                let teaser = magazine::excerpt(&item.title, item.summary.as_deref());
                if !teaser.is_empty() {
                    copy = copy.push(
                        widget::text(teaser)
                            .size(if lead { 16. } else { 14. })
                            .line_height(1.36)
                            .wrapping(Wrapping::WordOrGlyph)
                            .ellipsize(limit(if lead { 3 } else { 1 })),
                    );
                }
            }
            let copy = Self::with_status(copy, item, false);
            let picture = image.map(|img| {
                let w = if !side {
                    Fill
                } else if lead {
                    iced::Length::Fixed(width * 0.43)
                } else {
                    iced::Length::Fixed(if wide { 150. } else { 94. })
                };
                widget::container(
                    widget::image(img.clone())
                        .width(Fill)
                        .height(Fill)
                        .content_fit(iced::ContentFit::Contain)
                        .border_radius(8.),
                )
                .width(w)
                .height(height)
                .center_y(height)
            });
            let body: Element<'static, Message> = match picture {
                Some(pic) if !side => widget::Column::new()
                    .width(Fill)
                    .spacing(12)
                    .push(pic)
                    .push(copy)
                    .into(),
                Some(pic) => widget::Row::new()
                    .width(Fill)
                    .spacing(if wide { 22 } else { 12 })
                    .align_y(Alignment::Center)
                    .push(copy)
                    .push(pic)
                    .into(),
                None => copy.into(),
            };
            let button = button::custom(body)
                .name(item.title.clone())
                .description(accessible_story(item))
                .padding([12, 10])
                .width(Fill)
                .class(theme::Button::ListItem([9.; 4]))
                .selected(selected)
                .on_press(Message::Open(item.stable_id.clone()));
            widget::context_menu(button, Some(story_menu(item))).on_surface_action(Message::Surface)
        });
        let entry = widget::container(story)
            .width(Fill)
            .id(reveal::id(&item.stable_id));
        if let Some(url) = item.thumbnail_url.as_deref() {
            let resolution = crate::media::cover_width(height as u16, self.display_scale);
            Sensor::new(entry)
                .key((url.to_owned(), resolution, lead))
                .anticipate(240.)
                .on_show(move |_| Message::Cover(url.to_owned(), resolution, lead))
                .on_hide(Message::CoverHidden)
                .into()
        } else {
            entry.into()
        }
    }
}
