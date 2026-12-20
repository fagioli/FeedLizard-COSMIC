// SPDX-License-Identifier: MPL-2.0
//! Find within the displayed document. The query and hits live only in the pane.
use super::*;
use cosmic::iced::advanced::text::{self as shaping, Affinity, Ellipsize, Paragraph as _};
use cosmic::iced::{Color, alignment};
use regex::RegexBuilder;

const LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Hit {
    block: usize,
    byte: usize,
    // Page offsets omit whitespace that pagination may trim at a fold.
    start: usize,
    end: usize,
}

pub(super) struct Search {
    query: String,
    hits: Vec<Hit>,
    selected: usize,
    origin: ReadingPosition,
    anchor: usize,
    pending: bool,
    pub focused: bool,
}

impl Search {
    fn collect(doc: &Document, query: &str) -> Vec<Hit> {
        let pattern = query
            .split_whitespace()
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join(r"\s+");
        if pattern.is_empty() {
            return vec![];
        }
        let Ok(regex) = RegexBuilder::new(&pattern).case_insensitive(true).build() else {
            return vec![];
        };
        let mut hits = Vec::new();
        let mut offset = 0;
        for (block, item) in doc.blocks.iter().enumerate() {
            let Some((_, text, _)) = item.as_text() else {
                offset += 1;
                continue;
            };
            let mut prev = 0;
            for found in regex.find_iter(text) {
                offset += pages::text_length(&text[prev..found.start()]);
                let start = offset;
                offset += pages::text_length(found.as_str());
                hits.push(Hit {
                    block,
                    byte: found.start(),
                    start,
                    end: offset,
                });
                if hits.len() > LIMIT {
                    return hits;
                }
                prev = found.end();
            }
            offset += pages::text_length(&text[prev..]);
        }
        hits
    }

    fn count(&self) -> usize {
        self.hits.len().min(LIMIT)
    }

    fn label(&self) -> String {
        if self.query.trim().is_empty() || self.pending {
            String::new()
        } else if self.hits.is_empty() {
            "No matches".into()
        } else {
            let more = if self.hits.len() > LIMIT { "+" } else { "" };
            format!("{} / {}{more}", self.selected + 1, self.count())
        }
    }

    pub fn bar(&self, width: f32) -> Element<'_, Msg> {
        let input = widget::search_input(
            if width < 430. {
                "Find"
            } else {
                "Find in article"
            },
            self.query.as_str(),
        )
        .id(super::find_id())
        .on_input(Msg::FindText)
        .on_focus(Msg::FindFocus(true))
        .on_unfocus(Msg::FindFocus(false));
        let input = if self.query.is_empty() {
            input
        } else {
            input.on_clear(Msg::FindText(String::new()))
        };
        let step = |icon, label, forward| {
            button::icon(icon::from_name(icon))
                .name(label)
                .tooltip(label)
                .on_press_maybe((self.count() > 0).then_some(Msg::FindStep(forward)))
        };
        let bar = widget::Row::new()
            .align_y(Alignment::Center)
            .spacing(if width < 440. { 2 } else { 8 })
            .push(widget::container(input).width(Length::Fill))
            .push(
                widget::container(text::caption_heading(self.label()).class(theme::Text::Accent))
                    .padding([0, 6]),
            )
            .push(step(
                "go-up-symbolic",
                "Previous match (Shift+Enter)",
                false,
            ))
            .push(step("go-down-symbolic", "Next match (Enter)", true))
            .push(action(
                "window-close-symbolic",
                "Close Find (Esc)",
                Msg::Back,
            ));
        widget::container(widget::container(bar).max_width(760))
            .padding([4, if width < 440. { 6 } else { 12 }])
            .center_x(Length::Fill)
            .center_y(48)
            .into()
    }
}

impl Reading {
    pub fn finding(&self) -> bool {
        self.find.is_some()
    }

    pub fn find_focused(&self) -> bool {
        self.find.as_ref().is_some_and(|s| s.focused)
    }

    pub fn close_find(&mut self) {
        if self.find.take().is_some() {
            self.focus_activity();
        }
    }

    pub(super) fn open_find(&mut self) -> Effect {
        let Some(story) = self.story() else {
            return Effect::None;
        };
        if self.contents.is_some() {
            return Effect::None;
        }
        if self.find.is_none() {
            let origin = self.position().1;
            let anchor = if self.paged {
                self.pages.borrow().current_anchor()
            } else {
                self.scroll.page_anchor(&story.doc).unwrap_or(0)
            };
            self.find = Some(Search {
                query: String::new(),
                hits: vec![],
                selected: 0,
                origin,
                anchor,
                focused: true,
                pending: false,
            });
        }
        if let Some(search) = &mut self.find {
            search.focused = true;
        }
        self.tools = false;
        self.focus_activity();
        Effect::FocusFind
    }

    pub(super) fn find_text(&mut self, query: String) -> Effect {
        let Some(search) = self.find.as_mut() else {
            return Effect::None;
        };
        search.query = query.chars().take(256).collect();
        search.pending = true;
        if search.query.trim().is_empty() {
            return self.apply_find();
        }
        Effect::WaitForFind(search.query.clone())
    }

    pub(super) fn finish_find(&mut self, query: &str) -> Effect {
        if !self
            .find
            .as_ref()
            .is_some_and(|s| s.pending && s.query == query)
        {
            return Effect::None;
        }
        self.apply_find()
    }

    fn apply_find(&mut self) -> Effect {
        let (Some(search), Some(story)) = (&self.find, self.story()) else {
            return Effect::None;
        };
        let hits = Search::collect(&story.doc, &search.query);
        let search = self.find.as_mut().unwrap();
        let had_match = search.count() > 0;
        search.pending = false;
        search.hits = hits;
        let first = search.hits.partition_point(|h| h.start < search.anchor);
        search.selected = if first < search.count() { first } else { 0 };
        if had_match && search.hits.is_empty() {
            // Don't strand the reader at the last match of a partial query.
            let original = search.origin;
            if self.paged {
                self.pages
                    .get_mut()
                    .restore(original.anchor, original.progress);
            } else {
                self.scroll = scroll::Tracker::default();
                self.scroll.restore(original.anchor);
                self.progress = original.progress;
                return Effect::ScrollTo(self.progress);
            }
        }
        self.go_to_hit()
    }

    pub(super) fn find_step(&mut self, forward: bool) -> Effect {
        if self.find.as_ref().is_some_and(|s| s.pending) {
            return self.apply_find();
        }
        let Some(s) = self.find.as_mut().filter(|s| s.count() > 0) else {
            return Effect::None;
        };
        let step = if forward { 1 } else { s.count() - 1 };
        s.selected = (s.selected + step) % s.count();
        self.go_to_hit()
    }

    fn go_to_hit(&mut self) -> Effect {
        let Some(&hit) = self.find.as_ref().and_then(|s| s.hits.get(s.selected)) else {
            return Effect::None;
        };
        if self.paged {
            self.pages.get_mut().jump(hit.start);
            return Effect::None;
        }
        if let Some((block, line)) = self.match_target() {
            self.scroll.show_match(block, line);
            return Effect::LocateHeading;
        }
        Effect::None
    }

    pub(super) fn match_target(&self) -> Option<(usize, f32)> {
        let search = self.find.as_ref()?;
        let hit = search.hits.get(search.selected)?;
        let width = self.scroll_width.get();
        let typeface = Typeface::new(self.zoom, width, self.style);
        let (style, value, _) = self.story()?.doc.blocks.get(hit.block)?.as_text()?;
        let y = match_line(typeface, width, style, value, hit.byte);
        Some((hit.block, y))
    }

    pub(super) fn marks(&self, offset: usize) -> Marks<'_> {
        let Some(s) = self.find.as_ref().filter(|s| s.count() > 0) else {
            return Marks::default();
        };
        let hits = &s.hits[..s.count()];
        Marks {
            offset,
            hits: &hits[hits.partition_point(|h| h.end <= offset)..],
            active: hits[s.selected].start,
        }
    }
}

// A single paragraph can be taller than the window. Measure its actual
// wrapped line with the same font and shaping used for display.
fn match_line(typeface: Typeface, width: f32, style: PageStyle, text: &str, byte: usize) -> f32 {
    type Paragraph = <cosmic::Renderer as shaping::Renderer>::Paragraph;
    let (x, y) = Typeface::insets(style);
    let (value, byte, width) = if matches!(style, PageStyle::TableRow { .. }) {
        let left = text[..byte].rfind('\t').map_or(0, |i| i + 1);
        let cell = text[left..].split('\t').next().unwrap_or_default();
        (
            cell,
            byte - left,
            (width / text.split('\t').count() as f32).floor(),
        )
    } else {
        (text, byte, width)
    };
    if byte == 0 {
        return y as f32;
    }
    let (font, size, leading) = typeface.metrics(style);
    let paragraph = Paragraph::with_text(shaping::Text {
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
    });
    let mut lines = value[..byte].split('\n');
    let column = lines.next_back().unwrap_or_default().len();
    let line = lines.count();
    y as f32
        + paragraph
            .cursor_position(line, column, Affinity::After)
            .map_or(0., |p| p.y)
}

#[derive(Default)]
pub(super) struct Marks<'a> {
    offset: usize,
    hits: &'a [Hit],
    active: usize,
}

#[derive(Debug, PartialEq)]
pub(super) struct Mark {
    pub start: usize,
    pub end: usize,
    pub active: bool,
}

impl Mark {
    pub fn paint<'a>(&self, piece: Span<'a, String>) -> Span<'a, String> {
        let piece = if self.active {
            piece
                .background(Color::from_rgb8(255, 199, 85))
                .color(Color::from_rgb8(46, 30, 5))
        } else {
            piece.background(Color::from_rgba8(51, 173, 188, 0.24))
        };
        piece.border(cosmic::iced::Border::default().rounded(3))
    }
}

impl Marks<'_> {
    pub fn image(&mut self) {
        self.offset += 1;
    }

    // Convert offsets to UTF-8 boundaries in this particular cell or page
    // fragment. A phrase crossing a page fold can be highlighted on both sides.
    pub fn take(&mut self, value: &str) -> Vec<Mark> {
        let mut marks: Vec<Mark> = vec![];
        let Some(first) = self.hits.first() else {
            return marks;
        };
        if self.offset + value.len() <= first.start {
            self.offset += pages::text_length(value);
            return marks;
        }
        let mut painting = false;
        let base = self.offset;
        for (pos, ch) in value.char_indices() {
            if ch.is_whitespace() {
                continue;
            }
            let Some(hit) = self.hits.first() else { break };
            if self.offset >= hit.start {
                let active = self.active == hit.start;
                // Rich text computes a glyph range per decorated span. Keep
                // a dense one-letter query in a very long block inexpensive.
                if self.offset == hit.start || self.offset == base {
                    painting = marks.len() < 128 || active;
                    if painting {
                        marks.push(Mark {
                            start: pos,
                            end: pos + ch.len_utf8(),
                            active,
                        });
                    }
                } else if painting && let Some(mark) = marks.last_mut() {
                    mark.end = pos + ch.len_utf8();
                }
            }
            self.offset += ch.len_utf8();
            if self.offset >= hit.end {
                self.hits = &self.hits[1..];
            }
        }
        marks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn doc(markup: &str) -> Document {
        feedlizard_reader::parse_feed_html(markup, None).unwrap()
    }

    #[test]
    fn literal_unicode_phrases_keep_byte_positions_across_images_and_links() {
        let article = doc(
            "<h1>✨</h1><img src='https://example.org/p.jpg'><p>é <a href='https://example.org/'>C++</a> Café<br>noir.</p><p>Noir.</p>",
        );
        let hits = Search::collect(&article, " c++   CAFÉ noir. ");
        assert_eq!(
            hits,
            [Hit {
                block: 2,
                byte: 3,
                start: 6,
                end: 19
            }]
        );
        let mut marks = Marks {
            hits: &hits,
            active: 6,
            offset: 0,
        };
        assert!(marks.take("✨").is_empty());
        marks.image();
        let left = "é C++ Café";
        assert_eq!(
            marks.take(left),
            [Mark {
                start: 3,
                end: left.len(),
                active: true
            }]
        );
        assert_eq!(
            marks.take("noir."),
            [Mark {
                start: 0,
                end: 5,
                active: true
            }]
        );
        assert!(marks.take("Noir.").is_empty());
        assert!(Search::collect(&article, "noir. noir.").is_empty());
        assert!(Search::collect(&article, "  ").is_empty());
    }

    #[test]
    fn table_cells_and_fragments_use_the_same_coordinates_as_the_full_story() {
        let hits = Search::collect(
            &doc("<p>A very long story, a very long story.</p>"),
            "long story",
        );
        let mut marks = Marks {
            offset: hits[0].start + 4,
            active: hits[1].start,
            hits: &hits,
        };
        assert_eq!(
            marks.take(" story, a "),
            [Mark {
                start: 1,
                end: 6,
                active: false
            }]
        );
        assert_eq!(
            marks.take("very long"),
            [Mark {
                start: 5,
                end: 9,
                active: true
            }]
        );
        assert_eq!(
            marks.take("story."),
            [Mark {
                start: 0,
                end: 5,
                active: true
            }]
        );
    }

    #[test]
    fn a_frequent_term_is_bounded_and_the_selected_result_always_has_a_mark() {
        let value = "go ".repeat(LIMIT + 10);
        let hits = Search::collect(&doc(&value), "go");
        assert_eq!(hits.len(), LIMIT + 1);
        let mut marks = Marks {
            hits: &hits[..LIMIT],
            offset: 0,
            active: hits[LIMIT - 1].start,
        };
        let ranges = marks.take(&value);
        assert!(ranges.len() <= 129);
        assert!(ranges.last().unwrap().active);
        assert!(ranges.iter().all(|r| &value[r.start..r.end] == "go"));
    }
}
