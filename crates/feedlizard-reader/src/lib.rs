use ego_tree::{NodeRef, iter::Edge};
use scraper::{Html, node::Node};
use std::{error::Error, fmt};
use url::Url;

pub const MAX_HTML_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_BLOCKS: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Document {
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Block {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        text: String,
        links: Vec<Link>,
    },
    StyledText {
        style: PageStyle,
        text: String,
        links: Vec<Link>,
    },
    Quote(String),
    Code(String),
    ListItem(String),
    Image {
        url: String,
        alt: String,
    },
}

impl Block {
    pub fn as_text(&self) -> Option<(PageStyle, &str, &[Link])> {
        Some(match self {
            Self::Heading { level, text } => (PageStyle::Heading(*level), text, &[]),
            Self::Paragraph { text, links } => (PageStyle::Body, text, links),
            Self::StyledText { style, text, links } => (*style, text, links),
            Self::Quote(text) => (PageStyle::Quote, text, &[]),
            Self::Code(text) => (PageStyle::Code, text, &[]),
            Self::ListItem(text) => (PageStyle::ListItem, text, &[]),
            Self::Image { .. } => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Link {
    /// Byte offset of the link text within its block or page fragment.
    pub start: usize,
    pub text: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PageStyle {
    Heading(u8),
    Body,
    Quote,
    Code,
    ListItem,
    /// A simple data row. The cell separator is a tab, which normal HTML
    /// text cannot contain after whitespace normalization.
    TableRow {
        header: bool,
        shaded: bool,
    },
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
    paginate_with_images(
        document,
        page_height,
        block_gap,
        |_, _| image_height,
        measure,
    )
}

/// Keep image chunks in the text coordinate system, even when an offline
/// reader uses a small caption or skips the picture entirely.
pub fn paginate_with_images(
    document: &Document,
    page_height: u32,
    block_gap: u32,
    image_size: impl Fn(&str, &str) -> u32,
    measure: impl Fn(&str, PageStyle) -> u32,
) -> Vec<Page> {
    let page_height = page_height.max(1);
    let mut pages = Vec::new();
    let mut chunks = Vec::new();
    let mut remaining = page_height;
    for (index, block) in document.blocks.iter().enumerate() {
        if let Block::Image { url, alt } = block {
            let image_height = image_size(url, alt);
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
            if image_height != 0 {
                remaining = remaining
                    .saturating_sub(image_height)
                    .saturating_sub(block_gap);
            }
            continue;
        }

        let (style, text, links) = block.as_text().expect("images are handled separately");
        if let PageStyle::TableRow { header, .. } = style {
            // Keep cells together and, where possible, start a table with
            // both its heading and first row visible. Oversize rows use the
            // same scroll fallback as oversize figures in a tiny window.
            let height = measure(text, style);
            let next = document
                .blocks
                .get(index + 1)
                .and_then(Block::as_text)
                .filter(|(style, _, _)| matches!(style, PageStyle::TableRow { header: false, .. }));
            let needed = if header && let Some((s, t, _)) = next {
                height.saturating_add(measure(t, s))
            } else {
                height
            };
            if !chunks.is_empty() && needed > remaining {
                pages.push(Page {
                    chunks: std::mem::take(&mut chunks),
                });
                remaining = page_height;
            }
            chunks.push(PageChunk::Text {
                style,
                text: text.to_owned(),
                links: links.to_vec(),
            });
            remaining = remaining.saturating_sub(height);
            if next.is_none() {
                remaining = remaining.saturating_sub(block_gap);
            }
            continue;
        }
        let mut start = 0;
        while start < text.len() {
            let tail = &text[start..];
            let fit = fitting_prefix(tail, style, remaining, &measure);
            let mut end = start + fit;
            if end < text.len() {
                // Keep whole words together and prefer complete lines of code.
                let boundary = if style == PageStyle::Code {
                    if tail[fit..].starts_with('\n') {
                        Some(fit)
                    } else {
                        tail[..fit].rfind('\n')
                    }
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
            // Start a section on the next page if only the heading (or part
            // of it) fits here. Never force a break on an empty page.
            if start == 0 && !chunks.is_empty() && matches!(style, PageStyle::Heading(_)) {
                let needs_break = end < text.len()
                    || document.blocks.get(index + 1).is_some_and(|next| {
                        let first_line = match next.as_text() {
                            Some((style, text, _)) => {
                                let first = text.split_whitespace().next().unwrap_or_default();
                                measure(&first[..first.floor_char_boundary(32)], style)
                            }
                            None => match next {
                                Block::Image { url, alt } => image_size(url, alt),
                                _ => 0,
                            },
                        };
                        height.saturating_add(block_gap).saturating_add(first_line) > remaining
                    });
                if needs_break {
                    pages.push(Page {
                        chunks: std::mem::take(&mut chunks),
                    });
                    remaining = page_height;
                    continue;
                }
            }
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

/// Exponential lookahead limits how much text the renderer lays out when a very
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

pub fn clipped_links(text: &str, links: &[Link], start: usize, end: usize) -> Vec<Link> {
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
    // A text-only feed has no block tags. Respect blank lines without
    // treating ordinary hard-wrapped prose or HTML indentation as paragraphs.
    if !input.contains('<') && input.contains(['\r', '\n']) {
        let mut inline = InlineText::default();
        for text in html
            .tree
            .root()
            .descendants()
            .filter_map(|n| n.value().as_text())
        {
            for line in text.lines() {
                if line.trim().is_empty() {
                    inline.flush(PageStyle::Body, &mut blocks)?;
                } else {
                    inline.append(line, PageStyle::Body);
                    inline.pending_space = true;
                }
            }
        }
        inline.flush(PageStyle::Body, &mut blocks)?;
        return Ok(Document { blocks });
    }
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
    let mut blocks = Vec::new();
    collect_blocks(article_body(html.tree.root()), Some(&base), &mut blocks)?;
    Ok(Document { blocks })
}

// Accumulate each text node once. Rescanning every candidate's descendants
// would make deeply nested article or entry-content wrappers quadratic.
fn article_body(root: NodeRef<'_, Node>) -> NodeRef<'_, Node> {
    const MIN_BYTES: usize = 120;
    struct Region<'a> {
        node: NodeRef<'a, Node>,
        bytes: usize,
        explicit: bool,
        body: Option<NodeRef<'a, Node>>,
    }
    let body_selector = scraper::Selector::parse(
        "[itemprop='articleBody'], .entry-content, .wp-block-post-content, .article-body, .article-content, .post-content, #article-body, #article-content",
    )
    .expect("valid article body selector");
    let mut regions: Vec<Region<'_>> = Vec::new();
    let mut fallback = root;
    let mut best = None;
    let mut best_size = 0;
    for (node, opening) in visible_edges(root) {
        if let Some(text) = node.value().as_text() {
            if opening && let Some(region) = regions.last_mut() {
                region.bytes += text.trim().len();
            }
            continue;
        }
        let Some(element) = scraper::ElementRef::wrap(node) else {
            continue;
        };
        let name = element.value().name();
        if opening {
            if name == "body" {
                fallback = node;
            }
            let explicit = body_selector.matches(&element);
            if explicit
                || matches!(name, "article" | "main")
                || element.attr("role") == Some("main")
            {
                regions.push(Region {
                    node,
                    bytes: 0,
                    explicit,
                    body: None,
                });
            }
        } else if let Some(region) = regions.pop_if(|r| r.node.id() == node.id()) {
            // Article cards are independent stories. Their text should not
            // inflate the score of a surrounding main or article.
            if name != "article"
                && let Some(parent) = regions.last_mut()
            {
                parent.bytes += region.bytes;
                let body = if region.explicit && region.bytes >= MIN_BYTES {
                    Some(node)
                } else {
                    region.body
                };
                if let Some(body) = body {
                    // Keep sibling sections together instead of dropping all
                    // but the longest part of a multipart article.
                    parent.body = Some(if parent.body.is_some() {
                        parent.node
                    } else {
                        body
                    });
                }
            } else if region.bytes >= MIN_BYTES && region.bytes > best_size {
                best_size = region.bytes;
                best = Some(region.body.unwrap_or(node));
            }
        }
    }
    best.unwrap_or(fallback)
}

// Scoring and rendering must see the same content, including when an entire
// article sits inside a hidden container.
fn visible_edges(root: NodeRef<'_, Node>) -> impl Iterator<Item = (NodeRef<'_, Node>, bool)> {
    let mut hidden = None;
    root.traverse().filter_map(move |edge| {
        let (child, opening) = match edge {
            Edge::Open(child) => (child, true),
            Edge::Close(child) => (child, false),
        };
        if let Some(id) = hidden {
            if !opening && child.id() == id {
                hidden = None;
            }
            return None;
        }
        if opening
            && let Some(element) = child.value().as_element()
            && (element.attr("hidden").is_some()
                || element.attr("aria-hidden") == Some("true")
                || matches!(
                    element.name(),
                    "head"
                        | "script"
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
            return None;
        }
        Some((child, opening))
    })
}

fn collect_blocks(
    node: NodeRef<'_, Node>,
    base: Option<&Url>,
    blocks: &mut Vec<Block>,
) -> Result<(), ReaderError> {
    let mut inline = InlineText::default();
    let mut styles = vec![PageStyle::Body];
    let mut lists = Vec::new();
    let mut table = None;

    for (child, opening) in visible_edges(node) {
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
        let nested_style = match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                Some(PageStyle::Heading(name.as_bytes()[1] - b'0'))
            }
            "blockquote" => Some(PageStyle::Quote),
            "pre" => Some(PageStyle::Code),
            "li" => Some(PageStyle::ListItem),
            "p" | "article" | "main" | "section" | "div" | "body" | "html" | "figure"
            | "figcaption" | "header" | "table" | "tr" | "td" | "th" | "caption" | "hr" | "ol"
            | "ul" | "dt" | "dd" => None,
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
                    // Publishers often separate paragraphs with <br><br>.
                    // Use real blocks so Scroll and Pages share the same gaps,
                    // link offsets and break opportunities. Keep single line
                    // breaks inside a paragraph and preformatted code intact.
                    if style == PageStyle::Code {
                        inline.text.push('\n');
                    } else if inline.text.ends_with('\n') {
                        inline.flush(style, blocks)?;
                    } else if !inline.text.is_empty() {
                        inline.text.push('\n');
                    }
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
                    let alt = element.attr("alt").unwrap_or_default().trim().to_owned();
                    push_block(blocks, Block::Image { url, alt })?;
                }
                continue;
            }
            _ => continue,
        };
        inline.flush(style, blocks)?;
        if name == "table" && opening && table.is_none() {
            table = Some(Table::default());
        }
        if let Some(t) = &mut table {
            t.record(element, opening, blocks);
            if name == "table" && !opening && t.depth == 0 {
                table.take().unwrap().finish(blocks);
            }
        }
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

// Many newsletters use tables for layout. Keep the ordinary document
// intact until every row has proved to be a rectangular set of text cells.
#[derive(Default)]
struct Table {
    depth: usize,
    unsupported: bool,
    start: Option<usize>,
    rows: usize,
    columns: usize,
    cells: usize,
    header: bool,
    next: usize,
    filled: Vec<bool>,
    used: [bool; 6],
}

impl Table {
    fn record(&mut self, element: &scraper::node::Element, opening: bool, blocks: &[Block]) {
        let name = element.name();
        if name == "table" {
            if opening {
                self.depth += 1;
                self.unsupported |= self.depth > 1 || element.attr("role") == Some("presentation");
            } else {
                self.depth = self.depth.saturating_sub(1);
            }
        }
        if self.unsupported {
            return;
        }
        match (name, opening) {
            ("tr", true) => {
                if self.start.is_none() {
                    self.start = Some(blocks.len());
                    self.next = blocks.len();
                }
                self.cells = 0;
            }
            ("tr", false) => {
                if self.rows == 0 {
                    self.columns = self.cells;
                }
                self.unsupported =
                    self.columns < 2 || self.cells != self.columns || self.rows >= MAX_BLOCKS;
                self.rows += 1;
            }
            ("th" | "td", true) => {
                self.header |= self.rows == 0 && name == "th";
                self.unsupported = element.attr("colspan").is_some()
                    || element.attr("rowspan").is_some()
                    || self.start.is_none()
                    || self.cells >= self.used.len()
                    || self.next != blocks.len();
                self.cells += 1;
            }
            ("th" | "td", false) => {
                let filled = self.next < blocks.len();
                if filled {
                    self.unsupported = self.next + 1 != blocks.len()
                        || !matches!(blocks.last(), Some(Block::Paragraph { text, .. }) if text.len() <= 512 && !text.contains(['\n', '\t']));
                    self.used[self.cells - 1] = true;
                    self.next = blocks.len();
                }
                self.filled.push(filled);
            }
            _ => {}
        }
    }

    fn finish(self, blocks: &mut Vec<Block>) {
        let Some(start) = self.start else { return };
        if self.unsupported
            || self.rows < 2
            || self.next != blocks.len()
            || self.filled.len() != self.rows * self.columns
            || self.used.iter().filter(|&&used| used).count() < 2
        {
            return;
        }
        let mut cells = blocks.split_off(start).into_iter();
        for (row, columns) in self.filled.chunks(self.columns).enumerate() {
            if !columns.contains(&true) {
                continue;
            }
            let mut text = String::new();
            let mut links = Vec::new();
            for (column, &filled) in columns.iter().enumerate() {
                // Suppress decorative columns (CSS bar charts, spacers)
                // but keep real missing values in their original column.
                if !self.used[column] {
                    continue;
                }
                if !text.is_empty() {
                    text.push('\t');
                }
                if !filled {
                    text.push('—');
                    continue;
                }
                let Some(Block::Paragraph {
                    text: value,
                    links: cell_links,
                }) = cells.next()
                else {
                    unreachable!("validated table cell")
                };
                for mut link in cell_links {
                    link.start += text.len();
                    links.push(link);
                }
                text.push_str(&value);
            }
            blocks.push(Block::StyledText {
                style: PageStyle::TableRow {
                    header: self.header && row == 0,
                    shaded: row % 2 == 1,
                },
                text,
                links,
            });
        }
    }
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
            PageStyle::Body => Block::Paragraph { text, links },
            PageStyle::TableRow { .. } => Block::StyledText { style, text, links },
            _ if !links.is_empty() => Block::StyledText { style, text, links },
            PageStyle::Heading(level) => Block::Heading { level, text },
            PageStyle::Code => Block::Code(text),
            PageStyle::Quote => Block::Quote(text),
            PageStyle::ListItem => Block::ListItem(text),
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
    fn double_breaks_split_paragraphs_without_losing_links_or_code() {
        let doc = parse_feed_html(
            "<br><a href='/issue'>Résumé<br/>\n \n<br />continued</a>!<BR><BR><BR>Last<br>line.<pre>A<br><br>B</pre>",
            Some("https://news.example"),
        ).unwrap();
        let [first, second, last, Block::Code(code)] = doc.blocks.as_slice() else {
            panic!("unexpected blocks: {:?}", doc.blocks);
        };
        for (block, label) in [(first, "Résumé"), (second, "continued")] {
            let (_, text, links) = block.as_text().unwrap();
            assert_eq!(links.len(), 1);
            assert_eq!(links[0].start, 0);
            assert_eq!(links[0].text, label);
            assert!(text.starts_with(label));
            assert_eq!(links[0].url, "https://news.example/issue");
        }
        assert_eq!(last.as_text().unwrap().1, "Last\nline.");
        assert_eq!(code, "A\n\nB");
    }

    #[test]
    fn plain_text_blank_lines_are_paragraphs_but_soft_wraps_are_spaces() {
        let doc = parse_feed_html("First &amp;\r\nsecond.\r\n \t\r\n\r\nThird.", None).unwrap();
        let text: Vec<_> = doc.blocks.iter().map(|b| b.as_text().unwrap().1).collect();
        assert_eq!(text, ["First & second.", "Third."]);
        let html = parse_feed_html("<p>First\n\n<em>second</em></p>", None).unwrap();
        assert_eq!(html.blocks.len(), 1);
        assert_eq!(html.blocks[0].as_text().unwrap().1, "First second");
    }

    #[test]
    fn table_rows_keep_missing_values_links_and_page_boundaries() {
        let doc = parse_feed_html(
            "<p>Intro</p><table><tr><th>Month</th><th>Count</th><th></th></tr>
            <tr><td>Février</td><td><a href='/n'>42</a></td><td><div></div></td></tr>
            <tr><td>March</td><td></td><td></td></tr></table><p>End</p>",
            Some("https://example.org"),
        )
        .unwrap();
        assert_eq!(doc.blocks.len(), 5);
        let (heading, title, _) = doc.blocks[1].as_text().unwrap();
        assert!(matches!(heading, PageStyle::TableRow { header: true, .. }));
        assert_eq!(title, "Month\tCount");
        let (_, second, links) = doc.blocks[2].as_text().unwrap();
        assert_eq!(second, "Février\t42");
        assert_eq!(links[0].start, "Février\t".len());
        assert_eq!(
            clipped_links(second, links, links[0].start, second.len())[0].start,
            0
        );
        assert_eq!(doc.blocks[3].as_text().unwrap().1, "March\t—");
        let pages = paginate(&doc, 21, 1, 10, |_, _| 10);
        assert_eq!(
            pages.iter().map(|p| p.chunks.len()).collect::<Vec<_>>(),
            [1, 2, 2]
        );
        let narrow = paginate(&doc, 4, 1, 10, |value, style| {
            if matches!(style, PageStyle::TableRow { .. }) {
                40
            } else {
                value.len() as u32
            }
        });
        assert!(narrow.iter().any(
            |p| matches!(p.chunks.as_slice(), [PageChunk::Text {text, ..}] if text == "Février\t42")
        ));
    }

    #[test]
    fn irregular_tables_preserve_their_contents_without_rewriting_columns() {
        for body in [
            "<tr><td colspan='2'>A</td><td>B</td></tr>",
            "<tr><td>A</td><td><p>B</p><p>C</p></td></tr>",
            "<tr><td><table><tr><td>A</td><td>B</td></tr></table></td></tr>",
            "<tr><td>A</td><td>B</td><td>C</td></tr>",
        ] {
            let doc = parse_feed_html(
                &format!("<table><tr><th>One</th><th>Two</th></tr>{body}</table>"),
                None,
            )
            .unwrap();
            assert!(
                doc.blocks
                    .iter()
                    .all(|block| matches!(block, Block::Paragraph { .. }))
            );
            assert_eq!(doc.blocks[2].as_text().unwrap().1, "A");
            assert_eq!(doc.blocks[3].as_text().unwrap().1, "B");
        }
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
    fn only_visible_story_text_counts_toward_selection() {
        let prose = "A full report with original interviews. ".repeat(8);
        let noise = "This is not the story. ".repeat(40);
        let html = format!(
            "<article hidden>{noise}</article>
             <div aria-hidden='true'><article>{noise}</article></div>
             <article><script>{noise}</script>Brief</article>
             <main><aside><article>{noise}</article></aside>
             <div class='entry-content'><p>{prose}</p></div>
             <article>{}</article></main>",
            "Related story. ".repeat(10)
        );
        let doc = extract_article(&html, "https://example.org/news").unwrap();
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].as_text().unwrap().1, prose.trim());
    }

    #[test]
    fn keeps_sibling_story_sections_inside_nested_wrappers() {
        let first = "The opening paragraphs. ".repeat(6);
        let last = "The closing paragraphs. ".repeat(9);
        let html = format!(
            "<article>{}<section class='entry-content'>{first}</section>
             <section class='entry-content'>{last}</section>{}</article>",
            "<div class='article-body'>".repeat(512),
            "</div>".repeat(512)
        );
        let doc = extract_article(&html, "https://example.org/news").unwrap();
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(doc.blocks[0].as_text().unwrap().1, first.trim());
        assert_eq!(doc.blocks[1].as_text().unwrap().1, last.trim());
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
    fn a_section_heading_stays_with_the_first_line_when_possible() {
        let document =
            parse_feed_html("<p>Intro</p><h2>Chapter 2</h2><p>Next line</p>", None).unwrap();
        for (height, lengths) in [(3, vec![1, 2]), (5, vec![3]), (1, vec![1, 1, 1])] {
            let pages = paginate(&document, height, 1, 1, |_, _| 1);
            assert_eq!(
                pages.iter().map(|p| p.chunks.len()).collect::<Vec<_>>(),
                lengths
            );
        }
    }

    #[test]
    fn offline_images_keep_their_anchors_without_taking_space_from_text() {
        let doc = parse_feed_html("<p>One</p><img src='https://example.org/one.png'><p>Two</p><img alt='Landscape' src='https://example.org/two.png'>", None).unwrap();
        let offline = paginate_with_images(
            &doc,
            34,
            2,
            |_, alt| if alt.is_empty() { 0 } else { 10 },
            |_, _| 10,
        );
        assert_eq!(offline.len(), 1);
        assert_eq!(offline[0].chunks.len(), 4);
        let online = paginate(&doc, 34, 2, 20, |_, _| 10);
        assert_eq!(online.len(), 2);
        assert_eq!(
            online
                .into_iter()
                .flat_map(|p| p.chunks)
                .collect::<Vec<_>>(),
            offline[0].chunks
        );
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
    fn styled_links_keep_their_style_and_byte_offsets_on_the_page() {
        let doc = parse_feed_html(
            "<h2><a href='/a'>Café</a></h2>
             <blockquote><p>See <a href='/b'>details</a></p></blockquote>
             <pre>  <a href='/c'>run()</a></pre>
             <ul><li><a href='/d'>More</a></li></ul>",
            Some("https://example.org/story"),
        )
        .unwrap();
        let pages = paginate(&doc, 200, 8, 40, |_, _| 20);
        let expected = [
            (PageStyle::Heading(2), "", "Café", "a"),
            (PageStyle::Quote, "See ", "details", "b"),
            (PageStyle::Code, "  ", "run()", "c"),
            (PageStyle::ListItem, "•  ", "More", "d"),
        ];
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].chunks.len(), expected.len());
        for (index, (style, prefix, label, path)) in expected.into_iter().enumerate() {
            assert_eq!(
                pages[0].chunks[index],
                PageChunk::Text {
                    style,
                    text: format!("{prefix}{label}"),
                    links: vec![Link {
                        start: prefix.len(),
                        text: label.into(),
                        url: format!("https://example.org/{path}"),
                    }],
                }
            );
        }
    }

    #[test]
    fn keeps_the_last_code_line_when_the_break_is_exact() {
        let doc = parse_feed_html("<pre>one\ntwo\nthree\nfour</pre>", None).unwrap();
        let pages = paginate(&doc, 2, 0, 1, |text, _| {
            1 + text.matches('\n').count() as u32
        });
        assert_eq!(pages.len(), 2);
        for (page, expected) in pages.iter().zip(["one\ntwo", "three\nfour"]) {
            assert!(matches!(
                page.chunks.as_slice(),
                [PageChunk::Text { text, style: PageStyle::Code, .. }] if text == expected
            ));
        }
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
