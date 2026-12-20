// SPDX-License-Identifier: MPL-2.0
use super::*;
use iced::advanced::text::{Ellipsize, EllipsizeHeightLimit, Wrapping};
use iced::widget::{Sensor, image::Handle};

const GAP: f32 = 14.;
const MARGIN: f32 = 14.;
const INSET: f32 = 12.;
// Construct the next row before its cover sensor's 320 px prefetch range.
const OVERSCAN: f32 = 420.;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct Card {
    feature: bool,
    art_height: u16,
    today: bool,
    queue: bool,
}

impl Card {
    fn body_height(self, resume: bool) -> f32 {
        let art = f32::from(self.art_height);
        if self.feature {
            return art;
        }
        art + 166. + if self.queue { 26. } else { 0. } + if resume { 26. } else { 0. }
    }
}

fn in_view(top: f32, height: f32, offset: f32, pane: f32) -> bool {
    top <= offset + pane + OVERSCAN && top + height >= offset - OVERSCAN
}

// In a short pane, put the headline beside the cover when it will fit.
fn side_by_side(size: Size) -> bool {
    size.width >= 680. || (size.width >= 540. && size.height < 440.)
}

fn stacked_art_height(card_width: f32, pane_height: f32) -> u16 {
    // Reserve space for the copy and padding without losing the thumbnail.
    ((card_width - 2. * INSET) * 0.523)
        .clamp(124., 240.)
        .min((pane_height - 208.).max(84.)) as u16
}

fn columns(width: f32) -> usize {
    (((width - 2. * MARGIN + GAP) / (292. + GAP)) as usize).clamp(1, 4)
}

// Keep a long feed body out of the layout cache and avoid slicing UTF-8.
pub(super) fn excerpt(title: &str, summary: Option<&str>) -> String {
    let Some(summary) = summary else {
        return String::new();
    };
    let snippet = summary.chars().take(600).collect::<String>();
    // Older feed imports inserted a space for every inline HTML tag, even
    // between a linked word and its punctuation. Repair cached previews too.
    let clean = crate::reading::clean_preview(&snippet);
    let title = title.trim();
    if clean.eq_ignore_ascii_case(title) {
        return String::new();
    }
    if let Some(body) = clean.strip_prefix(title).and_then(|s| s.strip_prefix(' ')) {
        return body.to_string();
    }
    clean
}

fn limit(lines: usize) -> Ellipsize {
    Ellipsize::End(EllipsizeHeightLimit::Lines(lines))
}

impl FeedLizard {
    pub(super) fn magazine_title(&self) -> Element<'_, Message> {
        let library = &self.library;
        let title = if !library.query.trim().is_empty() {
            "Search results".to_string()
        } else {
            match &library.scope {
                Scope::Morning => return widget::space().width(Fill).into(),
                Scope::Today => library.day.strftime("%A, %B %-d").to_string(),
                Scope::Library => "Library".into(),
                Scope::Unread => "Unread".into(),
                Scope::Starred => "Starred".into(),
                Scope::History => "History".into(),
                Scope::Continue => "Continue Reading".into(),
                Scope::Later => "Read Later".into(),
                Scope::Filtered(_) => return widget::space().width(Fill).into(),
                Scope::Folder(id) => library
                    .folders
                    .iter()
                    .find(|f| f.id == *id)
                    .map(|f| f.name.clone())
                    .unwrap_or_default(),
                Scope::Feed(id) => library
                    .feeds
                    .iter()
                    .find(|f| f.stable_id == *id)
                    .map(|f| f.display_name.clone())
                    .unwrap_or_default(),
            }
        };
        text::title3(title).width(Fill).ellipsize(limit(1)).into()
    }

    pub(super) fn magazine_rows(
        &self,
        size: Size,
        today: bool,
    ) -> widget::Column<'_, Message, cosmic::Theme> {
        let width = size.width;
        let items = &self.library.items;
        let queue = self.library.scope == Scope::Later && self.library.query.trim().is_empty();
        let mut rows = widget::Column::new()
            .width(Fill)
            .spacing(GAP)
            .padding([4., MARGIN]);
        let feature = side_by_side(size) && !items.is_empty();
        let mut top = 4.;
        if feature {
            let lead = Card {
                feature: true,
                art_height: (width * 0.245).clamp(220., 322.) as u16
                    + if queue { 25 } else { 0 }
                    + if items[0].resume.is_some() { 26 } else { 0 },
                today,
                queue,
            };
            top += lead.body_height(false) + 2. * INSET + GAP;
            rows = rows.push(self.card(&items[0], lead));
        }
        let rest = &items[usize::from(feature)..];
        let count = columns(width).min(rest.len().max(1));
        self.library.grid_layout.set((count, feature));
        let card_width = (width - 2. * MARGIN - (count - 1) as f32 * GAP) / count as f32;
        let selected = self
            .library
            .selected_index()
            .and_then(|i| i.checked_sub(usize::from(feature)))
            .map(|i| i / count);
        // Preserve the full scroll range without shaping offscreen text or
        // building context menus for every article on each page.
        let groups = rest.chunks(count).map(|group| {
            let art_height = if group.iter().any(|i| i.thumbnail_url.is_some()) {
                stacked_art_height(card_width, size.height)
            } else {
                0
            };
            let card = Card {
                feature: false,
                art_height,
                today,
                queue,
            };
            let height =
                card.body_height(group.iter().any(|item| item.resume.is_some())) + 2. * INSET;
            (group, card, height)
        });
        // A shorter refresh can leave a stale offset until the next redraw.
        // A pane that no longer scrolls won't emit any scroll event at all.
        let bottom = top + groups.clone().map(|(_, _, h)| h + GAP).sum::<f32>() - GAP;
        let offset = self.library.grid_y.min((bottom - size.height).max(0.));
        for (index, (group, card, height)) in groups.enumerate() {
            // Keyboard reveal looks up the selected card by widget id.
            let render = selected == Some(index) || in_view(top, height, offset, size.height);
            top += height + GAP;
            if !render {
                rows = rows.push(widget::space().width(Fill).height(height));
                continue;
            }
            let mut row = widget::Row::new().width(Fill).spacing(GAP);
            for item in group {
                row = row.push(self.card(item, card));
            }
            // Keep the last row aligned even when pagination ends mid-row.
            for _ in group.len()..count {
                row = row.push(widget::space().width(Fill));
            }
            rows = rows.push(row);
        }
        rows
    }

    fn card<'a>(&'a self, item: &'a ArticleListItem, card: Card) -> Element<'a, Message> {
        let selected = self.library.selected.as_ref() == Some(&item.stable_id);
        let image = item
            .thumbnail_url
            .as_ref()
            .and_then(|u| self.media.thumbnails.get(u));
        let pending = image.is_none()
            && item
                .thumbnail_url
                .as_deref()
                .is_some_and(|url| self.media.cover_pending(url));
        let key = (
            &item.stable_id,
            &item.title,
            &item.feed_name,
            &item.article_url,
            (item.published_at, item.updated_at),
            (item.is_unread, item.is_starred, item.later),
            item.resume,
            selected,
            card,
            (image.map(Handle::id), pending),
            item.summary
                .as_deref()
                .map(|s| &s.as_bytes()[..s.len().min(2400)]),
        );
        let lazy = widget::lazy(key, move |_| {
            Self::card_view(item, card, selected, image, pending)
        });
        let story = widget::container(lazy)
            .class(theme::Container::Primary)
            .id(reveal::id(&item.stable_id))
            .width(Fill);
        if let Some(url) = item.thumbnail_url.as_deref() {
            let width = crate::media::cover_width(card.art_height, self.display_scale);
            Sensor::new(story)
                .key((url.to_owned(), width, card.feature))
                .anticipate(320.)
                .on_show(move |_| Message::Cover(url.to_owned(), width, card.feature))
                // Sensor needs a hide callback to rearm on scroll-back.
                .on_hide(Message::CoverHidden)
                .into()
        } else {
            story.into()
        }
    }

    fn card_view(
        item: &ArticleListItem,
        card: Card,
        selected: bool,
        image: Option<&Handle>,
        pending: bool,
    ) -> Element<'static, Message> {
        let feature = card.feature;
        // Keep the headline in place while the cover arrives. A failed
        // request falls back to a typographic cover.
        let photo: Option<Element<'static, Message>> = if let Some(handle) = image {
            Some(
                widget::image(handle.clone())
                    .width(Fill)
                    .height(f32::from(card.art_height))
                    .content_fit(if feature {
                        iced::ContentFit::Contain
                    } else {
                        iced::ContentFit::Cover
                    })
                    .border_radius(9.)
                    .into(),
            )
        } else if pending {
            Some(
                widget::container(widget::space())
                    .width(Fill)
                    .height(f32::from(card.art_height))
                    .class(theme::Container::Card)
                    .into(),
            )
        } else if card.art_height > 0 {
            // A typographic cover preserves the grid even for text-only publications.
            let mut letter = item
                .feed_name
                .split_whitespace()
                .filter_map(|part| part.chars().find(|ch| ch.is_alphanumeric()))
                .take(2)
                .flat_map(char::to_uppercase)
                .collect::<String>();
            if letter.is_empty() {
                letter.push('¶');
            }
            let initials = widget::Column::new()
                .align_x(Alignment::Center)
                .spacing(5)
                .push(
                    widget::text(letter)
                        .font(font::semibold())
                        .size(if feature { 66. } else { 42. })
                        .class(theme::Text::Accent),
                )
                .push(widget::divider::horizontal::light())
                .push(
                    widget::text(item.feed_name.clone())
                        .size(13.)
                        .ellipsize(limit(1))
                        .center(),
                );
            let pattern = iced::widget::svg(iced::widget::svg::Handle::from_memory(
                &include_bytes!("../../../../data/typographic-cover.svg")[..],
            ))
            .content_fit(iced::ContentFit::Cover)
            .width(Fill)
            .height(Fill);
            let label = widget::container(widget::container(initials).max_width(172)).center(Fill);
            Some(
                widget::container(iced::widget::stack![pattern, label])
                    .width(Fill)
                    .height(f32::from(card.art_height))
                    .class(theme::Container::Card)
                    .into(),
            )
        } else {
            None
        };
        let headline = if feature {
            if card.art_height < 230 { 24. } else { 29. }
        } else if photo.is_none() {
            23.
        } else {
            20.
        };
        let mut details = widget::Column::new()
            .spacing(if feature { 12 } else { 8 })
            .width(Fill)
            .push(Self::story_meta(item, card.today, card.queue))
            .push(
                widget::text(reading::headline(&item.title))
                    .font(font::semibold())
                    .size(headline)
                    .line_height(1.18)
                    .wrapping(Wrapping::WordOrGlyph)
                    .ellipsize(limit(3)),
            );
        let summary = excerpt(&item.title, item.summary.as_deref());
        if !summary.is_empty() {
            let lines = if feature {
                if card.art_height < 235 || card.queue || item.resume.is_some() {
                    2
                } else {
                    3
                }
            } else if photo.is_none() && card.art_height > 0 {
                6
            } else {
                2
            };
            details = details.push(
                widget::text(summary)
                    .size(if feature { 16. } else { 14. })
                    .line_height(1.35)
                    .wrapping(Wrapping::WordOrGlyph)
                    .ellipsize(limit(lines)),
            );
        }
        let body: Element<'static, Message> = if feature {
            let details = Self::with_status(details, item, card.queue);
            let mut row = widget::Row::new()
                .align_y(Alignment::Center)
                .spacing(18)
                .width(Fill)
                .height(f32::from(card.art_height));
            if let Some(photo) = photo {
                row = row.push(photo);
            }
            row.push(widget::container(details).width(Fill).padding([0, 10]))
                .into()
        } else {
            let height = card.body_height(item.resume.is_some());
            let mut column = widget::Column::new().spacing(10).width(Fill).height(height);
            let mut copy = widget::container(details)
                .width(Fill)
                .height(Fill)
                .padding([2, 5]);
            if let Some(photo) = photo {
                column = column.push(photo);
            } else {
                copy = copy.center_y(Fill);
            }
            // Align offline labels and reading progress along the bottom edge.
            Self::with_status(column.push(copy), item, card.queue).into()
        };
        let story = button::custom(body)
            .name(item.title.clone())
            .description(super::accessible_story(item))
            .width(Fill)
            .padding(INSET)
            .class(theme::Button::ListItem([12.; 4]))
            .selected(selected)
            .on_press(Message::Open(item.stable_id.clone()));
        widget::context_menu(story, Some(story_menu(item)))
            .on_surface_action(Message::Surface)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn card_excerpts_skip_repeated_titles_and_limit_long_bodies() {
        assert_eq!(excerpt("Linux", None), "");
        assert_eq!(excerpt("Linux", Some(" LINUX ")), "");
        assert_eq!(
            excerpt("Linux", Some("Linux\n A new\t desktop")),
            "A new desktop"
        );
        assert_eq!(excerpt("Linux", Some(&"星".repeat(900))), "星".repeat(600));
        assert_eq!(
            excerpt("Linux", Some("See ( the review ) , then read more .")),
            "See (the review), then read more."
        );
        assert_eq!(excerpt("Tools", Some("Using .NET 10")), "Using .NET 10");
    }

    #[test]
    fn offscreen_rows_reserve_the_same_space_as_cards_with_status() {
        let card = Card {
            feature: false,
            art_height: 158,
            today: false,
            queue: false,
        };
        assert_eq!(card.body_height(false) + 2. * INSET, 348.);
        let saved = Card {
            queue: true,
            ..card
        };
        assert_eq!(saved.body_height(false), card.body_height(false) + 26.);
        assert_eq!(saved.body_height(true), card.body_height(false) + 52.);
        let lead = Card {
            feature: true,
            ..saved
        };
        assert_eq!(lead.body_height(true), 158.);
    }

    #[test]
    fn window_covers_sensor_range_and_moves_in_both_directions() {
        let visible = |top, y| in_view(top, 350., y, 800.);
        assert!(visible(1120., 0.));
        assert!(!visible(1500., 0.));
        assert!(visible(1500., 2100.));
        assert!(!visible(0., 2100.));
        assert!(visible(0., 0.));
    }

    #[test]
    fn short_panes_make_room_for_the_headline() {
        assert!(side_by_side(Size::new(680., 720.)));
        assert!(side_by_side(Size::new(540., 439.)));
        assert!(!side_by_side(Size::new(540., 440.)));
        assert!(!side_by_side(Size::new(539., 320.)));
        assert_eq!(stacked_art_height(300., 200.), 84);
        assert_eq!(stacked_art_height(440., 320.), 112);
        assert_eq!(stacked_art_height(620., 720.), 240);
    }

    #[test]
    fn gallery_tracks_available_pane_width() {
        for (width, count) in [
            (320., 1),
            (600., 1),
            (680., 2),
            (920., 2),
            (1024., 3),
            (1320., 4),
            (2800., 4),
        ] {
            assert_eq!(columns(width), count);
        }
    }
}
