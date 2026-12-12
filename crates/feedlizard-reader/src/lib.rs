use scraper::{Html, node::Node};
use std::{error::Error, fmt};
use url::Url;

pub const MAX_HTML_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_BLOCKS: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading { level: u8, text: String },
    Paragraph { text: String, links: Vec<Link> },
    Quote(String),
    Code(String),
    ListItem(String),
    Image { url: String, alt: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Byte offset of the link text within its paragraph or page fragment.
    pub start: usize,
    pub text: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageStyle {
    Heading(u8),
    Body,
    Quote,
    Code,
    ListItem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageChunk {
    Text {
        style: PageStyle,
        text: String,
        links: Vec<Link>,
    },
    Image {
        url: String,
        alt: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub chunks: Vec<PageChunk>,
}

/// Escapes publisher text for clients that render inline markup. Links are resolved at parse time,
/// then checked again here because callers can also construct documents.
pub fn link_markup(text: &str, links: &[Link]) -> String {
    let mut markup = String::with_capacity(text.len());
    let mut offset = 0;
    for link in links {
        if link.start < offset
            || link.text.is_empty()
            || !text
                .get(link.start..)
                .is_some_and(|tail| tail.starts_with(&link.text))
            || safe_url(&link.url, None).is_none()
        {
            continue;
        }
        escape_markup(&mut markup, &text[offset..link.start]);
        markup.push_str("<a href=\"");
        escape_markup(&mut markup, &link.url);
        markup.push_str("\">");
        escape_markup(&mut markup, &link.text);
        markup.push_str("</a>");
        offset = link.start + link.text.len();
    }
    escape_markup(&mut markup, &text[offset..]);
    markup
}

fn escape_markup(output: &mut String, value: &str) {
    for ch in value.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            '\n' | '\r' | '\t' => output.push(ch),
            ch if ch.is_control() => output.push('�'),
            _ => output.push(ch),
        }
    }
}

pub fn paginate(
    document: &Document,
    page_height: u32,
    block_gap: u32,
    image_height: u32,
    measure: impl Fn(&str, PageStyle) -> u32,
) -> Vec<Page> {
    let page_height = page_height.max(1);
    let mut pages = Vec::new();
    let mut chunks = Vec::new();
    let mut remaining = page_height;
    for block in &document.blocks {
        if let Block::Image { url, alt } = block {
            if !chunks.is_empty() && image_height > remaining {
                pages.push(Page {
                    chunks: std::mem::take(&mut chunks),
                });
                remaining = page_height;
            }
            chunks.push(PageChunk::Image {
                url: url.clone(),
                alt: alt.clone(),
            });
            remaining = remaining
                .saturating_sub(image_height)
                .saturating_sub(block_gap);
            continue;
        }

        let (text, style) = page_text(block);
        let links = match block {
            Block::Paragraph { links, .. } => links.as_slice(),
            _ => &[],
        };
        let mut start = 0;
        while start < text.len() {
            let tail = &text[start..];
            let fit = fitting_prefix(tail, style, remaining, &measure);
            let mut end = start + fit;
            if end < text.len() {
                // Keep whole words together and prefer complete lines of code.
                let boundary = if style == PageStyle::Code {
                    tail[..fit].rfind('\n')
                } else if tail[fit..].starts_with(char::is_whitespace) {
                    Some(fit)
                } else {
                    tail[..fit].rfind(char::is_whitespace)
                };
                if let Some(split) = boundary.filter(|&index| index > 0) {
                    end = start + split;
                } else if !chunks.is_empty() {
                    pages.push(Page {
                        chunks: std::mem::take(&mut chunks),
                    });
                    remaining = page_height;
                    continue;
                } else if fit == 0 {
                    // Even an exceptionally small page must make progress.
                    end = start + tail.ceil_char_boundary(1);
                }
            }

            let visible = &text[start..end];
            let height = measure(visible, style);
            chunks.push(PageChunk::Text {
                style,
                text: visible.to_owned(),
                links: clipped_links(text, links, start, end),
            });
            remaining = remaining.saturating_sub(height).saturating_sub(block_gap);
            start = end;
            if let Some(ch) = text[start..].chars().next()
                && (ch == '\n' || (style != PageStyle::Code && ch.is_whitespace()))
            {
                start += ch.len_utf8();
            }
            if start < text.len() {
                pages.push(Page {
                    chunks: std::mem::take(&mut chunks),
                });
                remaining = page_height;
            }
        }
    }
    if !chunks.is_empty() || pages.is_empty() {
        pages.push(Page { chunks });
    }
    pages
}

fn page_text(block: &Block) -> (&str, PageStyle) {
    match block {
        Block::Heading { level, text } => (text, PageStyle::Heading(*level)),
        Block::Paragraph { text, .. } => (text, PageStyle::Body),
        Block::Quote(text) => (text, PageStyle::Quote),
        Block::Code(text) => (text, PageStyle::Code),
        Block::ListItem(text) => (text, PageStyle::ListItem),
        Block::Image { .. } => unreachable!("images are handled separately"),
    }
}

/// Exponential lookahead limits how much text Pango lays out when a very
/// long paragraph runs over many pages. Byte boundaries also allow wrapping
/// text without spaces (e.g. a long URL or a paragraph in Japanese).
fn fitting_prefix(
    text: &str,
    style: PageStyle,
    height: u32,
    measure: &impl Fn(&str, PageStyle) -> u32,
) -> usize {
    let mut low = 0;
    let mut high = text.ceil_char_boundary(256.min(text.len()));
    while measure(&text[..high], style) <= height {
        if high == text.len() {
            return high;
        }
        low = high;
        high = text.ceil_char_boundary((high * 2).min(text.len()));
    }
    while low < high {
        let middle = text.ceil_char_boundary(low + (high - low).div_ceil(2));
        if measure(&text[..middle], style) <= height {
            low = middle;
        } else {
            high = text.floor_char_boundary(middle - 1);
        }
    }
    low
}

fn clipped_links(text: &str, links: &[Link], start: usize, end: usize) -> Vec<Link> {
    let first = links.partition_point(|link| link.start.saturating_add(link.text.len()) <= start);
    links[first..]
        .iter()
        .take_while(|link| link.start < end)
        .filter_map(|link| {
            let left = start.max(link.start);
            let right = end.min(link.start.saturating_add(link.text.len()));
            let label = text.get(left..right)?;
            Some(Link {
                start: left - start,
                text: label.to_owned(),
                url: link.url.clone(),
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReaderError {
    InputTooLarge,
    TooManyBlocks,
    InvalidBaseUrl,
}

impl fmt::Display for ReaderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge => write!(formatter, "article HTML exceeds the reader limit"),
            Self::TooManyBlocks => write!(formatter, "article contains too many blocks"),
            Self::InvalidBaseUrl => write!(formatter, "article base URL is invalid"),
        }
    }
}

impl Error for ReaderError {}

pub fn parse_feed_html(input: &str, base_url: Option<&str>) -> Result<Document, ReaderError> {
    if input.len() > MAX_HTML_BYTES {
        return Err(ReaderError::InputTooLarge);
    }
    let base = base_url
        .map(Url::parse)
        .transpose()
        .map_err(|_| ReaderError::InvalidBaseUrl)?;
    let html = Html::parse_fragment(input);
    let mut blocks = Vec::new();
    for child in html.tree.root().children() {
        collect_blocks(child, base.as_ref(), &mut blocks)?;
    }
    Ok(Document { blocks })
}

/// Extracts the most likely article body from a complete webpage and converts
/// it into the same safe, semantic representation used by Pages.
pub fn extract_article(input: &str, base_url: &str) -> Result<Document, ReaderError> {
    if input.len() > MAX_HTML_BYTES {
        return Err(ReaderError::InputTooLarge);
    }
    let base = Url::parse(base_url).map_err(|_| ReaderError::InvalidBaseUrl)?;
    let html = Html::parse_document(input);
    let selectors = [
        "article",
        "main",
        "[role='main']",
        ".article-content",
        ".article-body",
        ".entry-content",
        ".post-content",
        "#article-content",
        "#article-body",
    ];
    let mut best = None;
    for selector_text in selectors {
        let Ok(selector) = scraper::Selector::parse(selector_text) else {
            continue;
        };
        let candidate = html
            .select(&selector)
            .map(|element| (element.text().map(str::len).sum::<usize>(), element))
            .filter(|(length, _)| *length >= 120)
            .max_by_key(|(length, _)| *length);
        if candidate.is_some() {
            best = candidate;
            break;
        }
    }
    let mut blocks = Vec::new();
    if let Some((_, element)) = best {
        // A publisher's article wrapper often includes its byline, share
        // controls, and related stories alongside the actual reading text.
        let body_selector = scraper::Selector::parse(
            "[itemprop='articleBody'], .entry-content, .wp-block-post-content, .article-body, .article-content, .post-content, #article-body, #article-content",
        )
        .expect("valid article body selector");
        let body = element
            .select(&body_selector)
            .filter(|body| {
                // A main container may also contain cards for other articles.
                !body
                    .ancestors()
                    .take_while(|node| node.id() != element.id())
                    .any(|node| {
                        node.value()
                            .as_element()
                            .is_some_and(|tag| tag.name() == "article")
                    })
            })
            .map(|body| (body.text().map(str::len).sum::<usize>(), body))
            .filter(|(length, _)| *length >= 120)
            .max_by_key(|(length, _)| *length)
            .map_or(element, |(_, body)| body);
        collect_blocks(*body, Some(&base), &mut blocks)?;
    } else if let Ok(selector) = scraper::Selector::parse("body")
        && let Some(body) = html.select(&selector).next()
    {
        collect_blocks(*body, Some(&base), &mut blocks)?;
    }
    Ok(Document { blocks })
}

fn collect_blocks(
    node: ego_tree::NodeRef<'_, Node>,
    base: Option<&Url>,
    blocks: &mut Vec<Block>,
) -> Result<(), ReaderError> {
    use ego_tree::iter::Edge;

    let mut inline = InlineText::default();
    let mut styles = vec![PageStyle::Body];
    let mut lists = Vec::new();
    let mut hidden = None;

    // Visit inline content just once, including nested links and images.
    // Iteration also keeps deeply nested publisher HTML off the call stack.
    for edge in node.traverse() {
        let (child, opening) = match edge {
            Edge::Open(child) => (child, true),
            Edge::Close(child) => (child, false),
        };
        if let Some(id) = hidden {
            if !opening && child.id() == id {
                hidden = None;
            }
            continue;
        }
        let style = *styles.last().expect("base style");
        if let Some(value) = child.value().as_text() {
            if opening {
                inline.append(value, style);
            }
            continue;
        }
        let Some(element) = child.value().as_element() else {
            continue;
        };
        let name = element.name();
        if opening
            && (element.attr("hidden").is_some()
                || element.attr("aria-hidden") == Some("true")
                || matches!(
                    name,
                    "script"
                        | "style"
                        | "noscript"
                        | "iframe"
                        | "object"
                        | "embed"
                        | "nav"
                        | "aside"
                        | "footer"
                        | "form"
                        | "template"
                        | "button"
                        | "svg"
                ))
        {
            hidden = Some(child.id());
            continue;
        }

        let nested_style = match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                Some(PageStyle::Heading(name.as_bytes()[1] - b'0'))
            }
            "blockquote" => Some(PageStyle::Quote),
            "pre" => Some(PageStyle::Code),
            "li" => Some(PageStyle::ListItem),
            "p" | "article" | "main" | "section" | "div" | "body" | "html" | "figure"
            | "figcaption" | "header" | "table" | "tr" | "td" | "th" | "hr" | "ol" | "ul"
            | "dt" | "dd" => None,
            "a" => {
                if opening {
                    inline.anchor = element
                        .attr("href")
                        .and_then(|href| safe_url(href, base))
                        .map(|url| (inline.text.len(), url));
                } else {
                    inline.finish_link();
                    inline.anchor = None;
                }
                continue;
            }
            "br" => {
                if opening {
                    inline.text.push('\n');
                    inline.pending_space = false;
                }
                continue;
            }
            "img" => {
                if opening
                    && let Some(url) = ["data-src", "data-lazy-src", "src"]
                        .into_iter()
                        .filter_map(|key| element.attr(key))
                        .find_map(|src| safe_url(src, base))
                {
                    inline.flush(style, blocks)?;
                    let alt = element
                        .attr("alt")
                        .unwrap_or("Article image")
                        .trim()
                        .to_owned();
                    push_block(blocks, Block::Image { url, alt })?;
                }
                continue;
            }
            _ => continue,
        };
        inline.flush(style, blocks)?;
        if let Some(style) = nested_style {
            if opening {
                styles.push(style);
            } else {
                styles.pop();
            }
        }
        match (name, opening) {
            ("ol", true) => {
                let start = element
                    .attr("start")
                    .and_then(|n| n.parse::<i64>().ok())
                    .unwrap_or(1);
                lists.push(Some(start));
            }
            ("ul", true) => lists.push(None),
            ("ol" | "ul", false) => {
                lists.pop();
            }
            ("li", true) => {
                inline.marker = Some(if let Some(Some(counter)) = lists.last_mut() {
                    let value = element
                        .attr("value")
                        .and_then(|n| n.parse::<i64>().ok())
                        .unwrap_or(*counter);
                    *counter = value.saturating_add(1);
                    format!("{value}.  ")
                } else {
                    "•  ".to_owned()
                });
            }
            ("li", false) => inline.marker = None,
            _ => {}
        }
    }
    inline.flush(PageStyle::Body, blocks)
}

#[derive(Default)]
struct InlineText {
    text: String,
    links: Vec<Link>,
    anchor: Option<(usize, String)>,
    pending_space: bool,
    marker: Option<String>,
}

impl InlineText {
    fn append(&mut self, value: &str, style: PageStyle) {
        if style == PageStyle::Code {
            self.text.push_str(value);
            return;
        }

        for ch in value.chars() {
            if ch.is_ascii_whitespace() {
                self.pending_space = !self.text.is_empty() && !self.text.ends_with('\n');
                continue;
            }
            if self.pending_space {
                self.text.push(' ');
                self.pending_space = false;
            }
            self.text.push(ch);
        }
    }

    fn finish_link(&mut self) {
        if let Some((start, url)) = self.anchor.as_mut() {
            let anchor = &self.text[*start..];
            let label = anchor.trim();
            if !label.is_empty() {
                self.links.push(Link {
                    start: self.text.len() - anchor.trim_start().len(),
                    text: label.to_owned(),
                    url: url.clone(),
                });
            }
            *start = 0;
        }
    }

    fn flush(&mut self, style: PageStyle, blocks: &mut Vec<Block>) -> Result<(), ReaderError> {
        self.finish_link();
        self.pending_space = false;
        let mut text = std::mem::take(&mut self.text);
        let mut links = std::mem::take(&mut self.links);
        if text.trim().is_empty() {
            return Ok(());
        }
        if style != PageStyle::Code {
            text.truncate(text.trim_end().len());
        }
        if style == PageStyle::ListItem
            && let Some(marker) = self.marker.take()
        {
            for link in &mut links {
                link.start += marker.len();
            }
            text.insert_str(0, &marker);
        }
        let block = match style {
            PageStyle::Heading(level) => Block::Heading { level, text },
            PageStyle::Code => Block::Code(text),
            PageStyle::Quote => Block::Quote(text),
            PageStyle::ListItem if links.is_empty() => Block::ListItem(text),
            _ => Block::Paragraph { text, links },
        };
        push_block(blocks, block)
    }
}

fn push_block(blocks: &mut Vec<Block>, block: Block) -> Result<(), ReaderError> {
    if blocks.len() >= MAX_BLOCKS {
        return Err(ReaderError::TooManyBlocks);
    }
    blocks.push(block);
    Ok(())
}

fn safe_url(value: &str, base: Option<&Url>) -> Option<String> {
    if value.trim().is_empty() {
        return None;
    }
    let parsed = Url::parse(value).ok().or_else(|| base?.join(value).ok())?;
    (matches!(parsed.scheme(), "http" | "https") && parsed.has_host()).then(|| parsed.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_semantics_and_resolves_safe_links() {
        let document = parse_feed_html("<h2>Heading</h2><p>Hello <a href='/story'>world</a>.</p><blockquote>Worth reading</blockquote>", Some("https://example.com/news/")).unwrap();
        assert_eq!(document.blocks.len(), 3);
        assert!(
            matches!(&document.blocks[0], Block::Heading { level: 2, text } if text == "Heading")
        );
        assert!(
            matches!(&document.blocks[1], Block::Paragraph { links, .. } if links[0].url == "https://example.com/story")
        );
    }

    #[test]
    fn drops_executable_content_and_dangerous_schemes() {
        let document = parse_feed_html("<script>alert(1)</script><p>Safe <a href='javascript:bad()'>link</a></p><img src='data:text/plain,no'>", None).unwrap();
        assert_eq!(
            document.blocks,
            vec![Block::Paragraph {
                text: "Safe link".into(),
                links: vec![]
            }]
        );
    }

    #[test]
    fn preserves_plain_text_feed_summaries() {
        let document = parse_feed_html(
            "A publisher-provided summary with no HTML wrapper.",
            Some("https://example.com/article"),
        )
        .unwrap();
        assert_eq!(
            document.blocks,
            vec![Block::Paragraph {
                text: "A publisher-provided summary with no HTML wrapper.".into(),
                links: vec![]
            }]
        );
    }

    #[test]
    fn preserves_standalone_source_links() {
        let document = parse_feed_html(
            "<div>Read more: <a href='/source'>Source</a></div>",
            Some("https://example.com/story"),
        )
        .unwrap();
        assert!(document.blocks.iter().any(|block| matches!(
            block,
            Block::Paragraph { links, .. }
                if links.iter().any(|link| link.text == "Source" && link.url == "https://example.com/source")
        )));
    }

    #[test]
    fn extracts_article_body_without_navigation_or_footer() {
        let document = extract_article(
            "<html><body><nav>Sections</nav><article><h1>Story</h1><p>This is the complete article body with enough meaningful text to qualify as readable content for the Pages reader. It contains additional context and detail for readers.</p><a href='/source'>Source</a></article><footer>Copyright</footer></body></html>",
            "https://example.com/news/story",
        )
        .unwrap();
        let rendered = format!("{document:?}");
        assert!(rendered.contains("complete article body"));
        assert!(rendered.contains("https://example.com/source"));
        assert!(!rendered.contains("Sections"));
        assert!(!rendered.contains("Copyright"));
    }

    #[test]
    fn prefers_story_text_inside_a_publisher_wrapper() {
        let prose = "A complete paragraph of reporting. ".repeat(6);
        let html = format!(
            "<article><header>by <a href='/author'>Writer</a></header><div class='entry-content'><p>{prose}</p></div><footer>Share</footer></article>"
        );
        let document = extract_article(&html, "https://example.com/story").unwrap();
        assert_eq!(
            document.blocks,
            vec![Block::Paragraph {
                text: prose.trim().into(),
                links: vec![]
            }]
        );
    }

    #[test]
    fn rejects_oversized_input() {
        assert_eq!(
            parse_feed_html(&"x".repeat(MAX_HTML_BYTES + 1), None),
            Err(ReaderError::InputTooLarge)
        );
    }

    #[test]
    fn pagination_is_deterministic_and_splits_oversized_paragraphs() {
        let document = Document {
            blocks: vec![Block::Paragraph {
                text: "one two three four five six seven eight".into(),
                links: vec![],
            }],
        };
        let measure = |text: &str, _: PageStyle| text.len() as u32;
        let first = paginate(&document, 12, 1, 8, measure);
        let second = paginate(&document, 12, 1, 8, measure);
        assert_eq!(first, second);
        assert!(first.len() >= 3);
        assert!(first.iter().all(|page| !page.chunks.is_empty()));
    }

    #[test]
    fn pagination_preserves_safe_article_links() {
        let document = Document {
            blocks: vec![Block::Paragraph {
                text: "Read the source".into(),
                links: vec![Link {
                    start: 9,
                    text: "source".into(),
                    url: "https://example.com/source".into(),
                }],
            }],
        };
        let pages = paginate(&document, 200, 8, 80, |text, _| text.len() as u32);
        assert!(pages.iter().flat_map(|page| &page.chunks).any(|chunk| {
            matches!(chunk, PageChunk::Text { links, .. } if links.iter().any(|link| link.text == "source" && link.url == "https://example.com/source"))
        }));
    }

    #[test]
    fn inline_links_keep_their_position_and_escape_publisher_markup() {
        let document = parse_feed_html(
            "<div>Café &amp; tea. Café <a href='/story?a=1&amp;b=2'>C<strong>afé</strong> &lt;2&gt;</a>!<br>Next line.</div>",
            Some("https://example.com/"),
        )
        .unwrap();
        let [Block::Paragraph { text, links }] = document.blocks.as_slice() else {
            panic!("expected one paragraph")
        };
        assert_eq!(text, "Café & tea. Café Café <2>!\nNext line.");
        assert_eq!(
            link_markup(text, links),
            "Café &amp; tea. Café <a href=\"https://example.com/story?a=1&amp;b=2\">Café &lt;2&gt;</a>!\nNext line."
        );
    }

    #[test]
    fn unsafe_or_invalid_link_spans_stay_plain_text() {
        let links = vec![
            Link {
                start: 0,
                text: "é".into(),
                url: "file:///etc/passwd".into(),
            },
            Link {
                start: 1,
                text: "é".into(),
                url: "https://example.com".into(),
            },
            Link {
                start: usize::MAX,
                text: "é".into(),
                url: "https://example.com".into(),
            },
        ];
        assert_eq!(link_markup("é & <b>", &links), "é &amp; &lt;b&gt;");
    }

    #[test]
    fn keeps_linked_images_in_order_and_omits_hidden_inline_content() {
        let document = parse_feed_html(
            "<p>Before<script>ignore()</script><span hidden>skip</span><a href='/photo'><img alt='Lake' data-src='/lake.jpg' src='data:,x'></a>After</p>",
            Some("https://example.com/story"),
        ).unwrap();
        assert_eq!(
            document.blocks,
            vec![
                Block::Paragraph {
                    text: "Before".into(),
                    links: vec![]
                },
                Block::Image {
                    url: "https://example.com/lake.jpg".into(),
                    alt: "Lake".into()
                },
                Block::Paragraph {
                    text: "After".into(),
                    links: vec![]
                },
            ]
        );
    }

    #[test]
    fn list_markers_and_code_indentation_survive_pagination() {
        let document = parse_feed_html(
            "<ol start='8'><li>First<ul><li>Nested</li></ul></li><li value='14'><a href='https://example.org'>Read</a></li><li>Last</li></ol><pre><code>fn main() {\n    run();\n}</code></pre>",
            None,
        ).unwrap();
        let pages = paginate(&document, 300, 12, 80, |_, _| 20);
        let text: Vec<_> = pages
            .iter()
            .flat_map(|page| &page.chunks)
            .filter_map(|chunk| {
                if let PageChunk::Text { text, .. } = chunk {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            text,
            [
                "8.  First",
                "•  Nested",
                "14.  Read",
                "15.  Last",
                "fn main() {\n    run();\n}"
            ]
        );
    }

    #[test]
    fn long_unbroken_unicode_links_split_across_pages_without_repeating_text() {
        let document = parse_feed_html(
            "<p><a href='https://example.org'>日本語の見出しです</a></p>",
            None,
        )
        .unwrap();
        let pages = paginate(&document, 4, 1, 1, |text, _| text.chars().count() as u32);
        assert_eq!(pages.len(), 3);
        let mut full = String::new();
        for page in pages {
            let [PageChunk::Text { text, links, .. }] = page.chunks.as_slice() else {
                panic!("expected one text fragment")
            };
            assert!(text.chars().count() <= 4);
            assert_eq!(links[0].start, 0);
            assert_eq!(links[0].text, *text);
            full.push_str(text);
        }
        assert_eq!(full, "日本語の見出しです");
    }
}
