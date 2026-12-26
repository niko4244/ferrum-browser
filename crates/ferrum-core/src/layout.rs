//! Block/inline layout. The output is a paint-ready tree of boxes and text
//! lines, plus clickable link regions.

use crate::css::{
    compute_style, root_style, Display, Style, Stylesheet, TextAlign, WhiteSpace,
};
use crate::dom::{is_skipped_tag, Document, NodeId, NodeKind};
use crate::error::BrowserError;
use url::Url;

const MAX_DEPTH: usize = 96;

pub trait TextMeasurer {
    fn measure(&self, text: &str, style: &Style) -> f32;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }
}

#[derive(Clone, Debug)]
pub struct LinkArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub href: String,
}

impl LinkArea {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.width && y >= self.y && y <= self.y + self.height
    }
}

#[derive(Clone, Debug)]
pub struct TextRun {
    pub text: String,
    pub style: Style,
    pub x: f32,
    /// Baseline y coordinate in page pixels.
    pub baseline: f32,
    pub width: f32,
    pub href: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LineBox {
    pub top: f32,
    pub height: f32,
    pub runs: Vec<TextRun>,
}

#[derive(Clone, Debug)]
pub struct LayoutBox {
    pub node: Option<NodeId>,
    pub tag: String,
    pub style: Style,
    pub rect: Rect,
    pub lines: Vec<LineBox>,
    pub children: Vec<LayoutBox>,
}

#[derive(Clone, Debug)]
pub struct RenderTree {
    pub root: LayoutBox,
    pub width: u32,
    pub content_height: f32,
    pub links: Vec<LinkArea>,
}

#[derive(Clone, Debug)]
enum InlineItem {
    Text {
        text: String,
        style: Style,
        href: Option<String>,
    },
    Break,
}

#[derive(Clone, Debug)]
struct PendingRun {
    text: String,
    style: Style,
    width: f32,
    href: Option<String>,
}

#[derive(Clone, Debug)]
struct TextToken {
    text: String,
    style: Style,
    width: f32,
    href: Option<String>,
    kind: TokenKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenKind {
    Word,
    Space,
    Break,
    Verbatim,
}

struct LayoutContext<'a> {
    doc: &'a Document,
    styles: Vec<Option<Style>>,
    measurer: &'a dyn TextMeasurer,
    links: Vec<LinkArea>,
}

/// Lay out a document. `viewport_width` is the CSS pixel width of the page.
pub fn layout_document(
    doc: &Document,
    stylesheet: &Stylesheet,
    viewport_width: u32,
    measurer: &dyn TextMeasurer,
) -> Result<RenderTree, BrowserError> {
    let width = viewport_width.max(240) as f32;
    let mut styles = vec![None; doc.nodes.len()];
    let root = root_style();
    for &child in &doc.nodes[doc.root].children {
        compute_styles_recursive(doc, stylesheet, child, &root, &mut styles, 0);
    }

    let mut context = LayoutContext {
        doc,
        styles,
        measurer,
        links: Vec::new(),
    };

    let mut root_box = LayoutBox {
        node: None,
        tag: "document".to_string(),
        style: root.clone(),
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width,
            height: 0.0,
        },
        lines: Vec::new(),
        children: Vec::new(),
    };

    if let Some(html) = doc.find_first("html") {
        let html_box = context.layout_block(html, 0.0, 0.0, width, 0, false, None);
        let height = html_box.rect.bottom().max(0.0);
        root_box.children.push(html_box);
        root_box.rect.height = height;
        Ok(RenderTree {
            root: root_box,
            width: width as u32,
            content_height: height,
            links: context.links,
        })
    } else {
        // Documents always get an html element from html5ever, but keep a
        // defensive path for synthetic DOMs.
        root_box.rect.height = 0.0;
        Ok(RenderTree {
            root: root_box,
            width: width as u32,
            content_height: 0.0,
            links: Vec::new(),
        })
    }
}

fn compute_styles_recursive(
    doc: &Document,
    sheet: &Stylesheet,
    id: NodeId,
    parent: &Style,
    styles: &mut [Option<Style>],
    depth: usize,
) {
    if depth > MAX_DEPTH {
        return;
    }
    match &doc.nodes[id].kind {
        NodeKind::Element(_) => {
            let style = compute_style(doc, id, sheet, parent);
            styles[id] = Some(style.clone());
            for &child in &doc.nodes[id].children {
                compute_styles_recursive(doc, sheet, child, &style, styles, depth + 1);
            }
        }
        _ => {
            for &child in &doc.nodes[id].children {
                compute_styles_recursive(doc, sheet, child, parent, styles, depth + 1);
            }
        }
    }
}

impl<'a> LayoutContext<'a> {
    fn style_of(&self, id: NodeId) -> Option<&Style> {
        self.styles.get(id).and_then(|style| style.as_ref())
    }

    /// Lay out one block-level box. `shrink_to_fit` is true for
    /// `display: inline-block` boxes, which take their content width (or their
    /// explicit `width`) instead of filling the parent. `align` places a
    /// shrink-to-fit box inside its parent according to the parent's
    /// `text-align`.
    fn layout_block(
        &mut self,
        id: NodeId,
        x: f32,
        y: f32,
        available_width: f32,
        depth: usize,
        shrink_to_fit: bool,
        align: Option<TextAlign>,
    ) -> LayoutBox {
        let style = self.style_of(id).cloned().unwrap_or_default();
        let tag = self.doc.tag(id).unwrap_or("").to_string();
        let border = style.border_width.max(0.0);
        let horizontal_margin = style.margin_left + style.margin_right;
        let horizontal_edge = style.padding_left + style.padding_right + border * 2.0;
        let available_content = (available_width - horizontal_margin - horizontal_edge).max(0.0);
        let mut content_width = if shrink_to_fit {
            match style.width {
                Some(width) => width.max(0.0),
                None => (self.max_content_width(id, 0) - horizontal_edge)
                    .max(0.0)
                    .min(available_content),
            }
        } else {
            match style.width {
                Some(width) => available_content.min(width.max(0.0)),
                None => available_content,
            }
        };
        if let Some(max_width) = style.max_width {
            content_width = content_width.min(max_width.max(0.0));
        }
        let box_width = content_width + horizontal_edge;
        let rect_x = if style.margin_left_auto && style.margin_right_auto {
            x + ((available_width - box_width) / 2.0).max(0.0)
        } else {
            match align {
                Some(TextAlign::Center) => x + ((available_width - box_width) / 2.0).max(0.0),
                Some(TextAlign::Right) => x + (available_width - box_width).max(0.0),
                _ => x + style.margin_left,
            }
        };
        let rect_y = y + style.margin_top;
        let content_x = rect_x + border + style.padding_left;
        let mut cursor_y = rect_y + border + style.padding_top;

        let mut children = Vec::new();
        let mut lines = Vec::new();

        if depth < MAX_DEPTH && tag != "hr" {
            let mut inline_items: Vec<InlineItem> = Vec::new();
            if tag == "li" {
                inline_items.push(InlineItem::Text {
                    text: "•  ".to_string(),
                    style: style.clone(),
                    href: None,
                });
            }
            for &child_id in &self.doc.nodes[id].children {
                let child_style = self.style_of(child_id).cloned();
                match &self.doc.nodes[child_id].kind {
                    NodeKind::Text(text) => {
                        if !text.is_empty() {
                            inline_items.push(InlineItem::Text {
                                text: text.clone(),
                                style: style.clone(),
                                href: None,
                            });
                        }
                    }
                    NodeKind::Element(element) => {
                        if is_skipped_tag(&element.tag) {
                            continue;
                        }
                        let Some(child_style) = child_style else {
                            continue;
                        };
                        if child_style.display == Display::None {
                            continue;
                        }
                        if element.tag == "br" {
                            inline_items.push(InlineItem::Break);
                        } else if child_style.display == Display::Block
                            || child_style.display == Display::InlineBlock
                        {
                            self.flush_inline(
                                &mut inline_items,
                                content_x,
                                &mut cursor_y,
                                content_width,
                                &style,
                                &mut lines,
                            );
                            let inline_block = child_style.display == Display::InlineBlock;
                            let align = inline_block.then_some(style.text_align);
                            let child_box = self.layout_block(
                                child_id,
                                content_x,
                                cursor_y,
                                content_width,
                                depth + 1,
                                inline_block,
                                align,
                            );
                            cursor_y = child_box.rect.bottom() + child_style.margin_bottom;
                            children.push(child_box);
                        } else {
                            let href = self.link_href_for(child_id);
                            self.collect_inline(child_id, &child_style, href, &mut inline_items, 0);
                        }
                    }
                    _ => {}
                }
            }
            self.flush_inline(
                &mut inline_items,
                content_x,
                &mut cursor_y,
                content_width,
                &style,
                &mut lines,
            );
        }

        let content_height = (cursor_y - (rect_y + border + style.padding_top)).max(0.0);
        let rect_height = border * 2.0 + style.padding_top + style.padding_bottom + content_height;

        LayoutBox {
            node: Some(id),
            tag,
            style,
            rect: Rect {
                x: rect_x,
                y: rect_y,
                width: box_width,
                height: rect_height,
            },
            lines,
            children,
        }
    }

    /// Approximate max-content width of an element: how wide its content
    /// wants to be when nothing wraps. Used to size inline-block boxes.
    fn max_content_width(&self, id: NodeId, depth: usize) -> f32 {
        if depth > MAX_DEPTH {
            return 0.0;
        }
        let Some(style) = self.style_of(id) else {
            return 0.0;
        };
        if style.display == Display::None {
            return 0.0;
        }
        let edge = style.padding_left + style.padding_right + style.border_width.max(0.0) * 2.0;
        let mut width = if let Some(width) = style.width {
            width.max(0.0) + edge
        } else {
            let mut widest = 0.0f32;
            let mut line = 0.0f32;
            for &child in &self.doc.nodes[id].children {
                match &self.doc.nodes[child].kind {
                    NodeKind::Text(text) => {
                        let collapsed = collapse_whitespace(text);
                        if !collapsed.is_empty() {
                            line += self.measurer.measure(&collapsed, style);
                        }
                    }
                    NodeKind::Element(element) => {
                        if is_skipped_tag(&element.tag) || element.tag == "br" {
                            continue;
                        }
                        let Some(child_style) = self.style_of(child) else {
                            continue;
                        };
                        if child_style.display == Display::None {
                            continue;
                        }
                        if child_style.display == Display::Inline {
                            line += self.max_content_width(child, depth + 1);
                        } else {
                            widest = widest.max(line);
                            line = 0.0;
                            let child_width = self.max_content_width(child, depth + 1)
                                + child_style.margin_left
                                + child_style.margin_right;
                            widest = widest.max(child_width);
                        }
                    }
                    _ => {}
                }
            }
            widest.max(line) + edge
        };
        if let Some(max_width) = style.max_width {
            width = width.min(max_width.max(0.0) + edge);
        }
        width
    }

    fn link_href_for(&self, id: NodeId) -> Option<String> {
        let element = self.doc.element(id)?;
        if element.tag != "a" {
            return None;
        }
        let raw = element.attr("href")?;
        resolve_href(&self.doc.url, raw)
    }

    fn collect_inline(
        &mut self,
        id: NodeId,
        style: &Style,
        href: Option<String>,
        output: &mut Vec<InlineItem>,
        depth: usize,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        match &self.doc.nodes[id].kind {
            NodeKind::Text(text) => {
                if !text.is_empty() {
                    output.push(InlineItem::Text {
                        text: text.clone(),
                        style: style.clone(),
                        href,
                    });
                }
            }
            NodeKind::Element(element) => {
                if is_skipped_tag(&element.tag) || style.display == Display::None {
                    return;
                }
                if element.tag == "br" {
                    output.push(InlineItem::Break);
                    return;
                }
                if element.tag == "img" {
                    let alt = element.attr("alt").unwrap_or("image");
                    output.push(InlineItem::Text {
                        text: format!("[{alt}]"),
                        style: style.clone(),
                        href,
                    });
                    return;
                }
                if element.tag == "input" {
                    let value = element
                        .attr("value")
                        .or_else(|| element.attr("placeholder"))
                        .unwrap_or("");
                    let kind = element.attr("type").unwrap_or("text");
                    let label = if !value.is_empty() {
                        value.to_string()
                    } else if kind == "checkbox" || kind == "radio" {
                        "[ ]".to_string()
                    } else {
                        " ".to_string()
                    };
                    output.push(InlineItem::Text {
                        text: format!(" {label} "),
                        style: style.clone(),
                        href,
                    });
                    return;
                }
                let child_href = if element.tag == "a" {
                    self.link_href_for(id).or(href)
                } else {
                    href
                };
                for &child in &self.doc.nodes[id].children {
                    let child_style = self.style_of(child).cloned().unwrap_or_else(|| style.clone());
                    self.collect_inline(child, &child_style, child_href.clone(), output, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn flush_inline(
        &mut self,
        items: &mut Vec<InlineItem>,
        content_x: f32,
        cursor_y: &mut f32,
        content_width: f32,
        block_style: &Style,
        lines: &mut Vec<LineBox>,
    ) {
        if items.is_empty() {
            return;
        }
        let taken = std::mem::take(items);
        let tokens = self.tokenize(&taken);
        if tokens.is_empty() {
            return;
        }
        let default_height = (block_style.font_size * block_style.line_height).round().max(10.0);
        let start_y = *cursor_y;
        let mut pending: Vec<PendingRun> = Vec::new();
        let mut line_width = 0.0f32;
        let mut line_height = default_height;
        let mut produced_any = false;

        let flush_line = |pending: &mut Vec<PendingRun>,
                          line_width: &mut f32,
                          line_height: &mut f32,
                          lines: &mut Vec<LineBox>,
                          links: &mut Vec<LinkArea>,
                          cursor_y: &mut f32| {
            while pending
                .last()
                .map(|run| run.text.chars().all(char::is_whitespace))
                .unwrap_or(false)
            {
                pending.pop();
            }
            let height = (*line_height).max(1.0);
            let top = *cursor_y;
            let align_offset = match block_style.text_align {
                TextAlign::Left => 0.0,
                TextAlign::Center => ((content_width - *line_width) / 2.0).max(0.0),
                TextAlign::Right => (content_width - *line_width).max(0.0),
            };
            let baseline = top + height * 0.76;
            let mut runs = Vec::with_capacity(pending.len());
            let mut run_x = content_x + align_offset;
            for item in pending.drain(..) {
                let width = item.width;
                if let Some(href) = &item.href {
                    if width > 0.0 {
                        links.push(LinkArea {
                            x: run_x,
                            y: top,
                            width,
                            height,
                            href: href.clone(),
                        });
                    }
                }
                runs.push(TextRun {
                    text: item.text,
                    style: item.style,
                    x: run_x,
                    baseline,
                    width,
                    href: item.href,
                });
                run_x += width;
            }
            lines.push(LineBox { top, height, runs });
            *cursor_y += height;
            *line_width = 0.0;
        };

        for token in tokens {
            match token.kind {
                TokenKind::Break => {
                    if pending.is_empty() {
                        line_height = default_height;
                    }
                    flush_line(
                        &mut pending,
                        &mut line_width,
                        &mut line_height,
                        lines,
                        &mut self.links,
                        cursor_y,
                    );
                    produced_any = true;
                }
                TokenKind::Space => {
                    if pending.is_empty() {
                        continue;
                    }
                    let kind = PendingRun {
                        text: token.text,
                        style: token.style,
                        width: token.width,
                        href: token.href,
                    };
                    line_width += kind.width;
                    line_height = line_height.max((kind.style.font_size * kind.style.line_height).round());
                    push_run(&mut pending, kind);
                }
                TokenKind::Word => {
                    let candidate = line_width + token.width;
                    if !pending.is_empty() && candidate > content_width + 0.5 {
                        flush_line(
                            &mut pending,
                            &mut line_width,
                            &mut line_height,
                            lines,
                            &mut self.links,
                            cursor_y,
                        );
                        line_height = default_height;
                    }
                    let style_height = (token.style.font_size * token.style.line_height)
                        .round()
                        .max(10.0);
                    line_height = line_height.max(style_height);
                    line_width += token.width;
                    push_run(
                        &mut pending,
                        PendingRun {
                            text: token.text,
                            style: token.style,
                            width: token.width,
                            href: token.href,
                        },
                    );
                    produced_any = true;
                }
                TokenKind::Verbatim => {
                    if !pending.is_empty() {
                        flush_line(
                            &mut pending,
                            &mut line_width,
                            &mut line_height,
                            lines,
                            &mut self.links,
                            cursor_y,
                        );
                    }
                    line_width = token.width;
                    line_height = (token.style.font_size * token.style.line_height)
                        .round()
                        .max(10.0);
                    push_run(
                        &mut pending,
                        PendingRun {
                            text: token.text,
                            style: token.style,
                            width: token.width,
                            href: token.href,
                        },
                    );
                    flush_line(
                        &mut pending,
                        &mut line_width,
                        &mut line_height,
                        lines,
                        &mut self.links,
                        cursor_y,
                    );
                    line_height = default_height;
                    produced_any = true;
                }
            }
        }
        if !pending.is_empty() || line_width > 0.0 {
            flush_line(
                &mut pending,
                &mut line_width,
                &mut line_height,
                lines,
                &mut self.links,
                cursor_y,
            );
            produced_any = true;
        }
        if !produced_any {
            *cursor_y = start_y;
        }
    }

    fn tokenize(&self, items: &[InlineItem]) -> Vec<TextToken> {
        let mut tokens = Vec::new();
        for item in items {
            match item {
                InlineItem::Break => tokens.push(TextToken {
                    text: String::new(),
                    style: Style::default(),
                    width: 0.0,
                    href: None,
                    kind: TokenKind::Break,
                }),
                InlineItem::Text { text, style, href } => {
                    if style.white_space == WhiteSpace::Pre {
                        for (index, line) in text.split('\n').enumerate() {
                            if index > 0 {
                                tokens.push(TextToken {
                                    text: String::new(),
                                    style: style.clone(),
                                    width: 0.0,
                                    href: href.clone(),
                                    kind: TokenKind::Break,
                                });
                            }
                            if !line.is_empty() {
                                let cleaned = line.replace('\t', "    ").trim_end_matches('\r').to_string();
                                let width = self.measurer.measure(&cleaned, style);
                                tokens.push(TextToken {
                                    text: cleaned,
                                    style: style.clone(),
                                    width,
                                    href: href.clone(),
                                    kind: TokenKind::Verbatim,
                                });
                            }
                        }
                        continue;
                    }
                    let mut word = String::new();
                    let push_word = |word: &mut String, tokens: &mut Vec<TextToken>| {
                        if word.is_empty() {
                            return;
                        }
                        let text = std::mem::take(word);
                        let width = self.measurer.measure(&text, style);
                        tokens.push(TextToken {
                            text,
                            style: style.clone(),
                            width,
                            href: href.clone(),
                            kind: TokenKind::Word,
                        });
                    };
                    for ch in text.chars() {
                        if ch.is_whitespace() {
                            push_word(&mut word, &mut tokens);
                            // Collapse runs of whitespace into one pending space.
                            let is_last_space = tokens
                                .last()
                                .map(|token| token.kind == TokenKind::Space)
                                .unwrap_or(false);
                            if !is_last_space {
                                let width = self.measurer.measure(" ", style);
                                tokens.push(TextToken {
                                    text: " ".to_string(),
                                    style: style.clone(),
                                    width,
                                    href: href.clone(),
                                    kind: TokenKind::Space,
                                });
                            }
                        } else {
                            word.push(ch);
                        }
                    }
                    push_word(&mut word, &mut tokens);
                }
            }
        }
        tokens
    }
}

fn collapse_whitespace(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut last_was_space = true;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !last_was_space {
                output.push(' ');
                last_was_space = true;
            }
        } else {
            output.push(ch);
            last_was_space = false;
        }
    }
    if output.ends_with(' ') {
        output.pop();
    }
    output
}

/// RenderTree helpers for reading the text that was actually laid out.
impl RenderTree {
    /// Text of every painted line, in layout order. Hidden elements
    /// (`display: none`), scripts and styles do not appear.
    pub fn visible_text(&self) -> String {
        let mut output = String::new();
        collect_visible_text(&self.root, &mut output);
        output
    }
}

fn collect_visible_text(layout: &LayoutBox, output: &mut String) {
    for line in &layout.lines {
        let mut line_text = String::new();
        for run in &line.runs {
            line_text.push_str(&run.text);
        }
        let trimmed = line_text.trim();
        if !trimmed.is_empty() {
            output.push_str(trimmed);
            output.push('\n');
        }
    }
    for child in &layout.children {
        collect_visible_text(child, output);
    }
}

fn push_run(pending: &mut Vec<PendingRun>, run: PendingRun) {
    if let Some(last) = pending.last_mut() {
        let same = last.href == run.href
            && last.style.color == run.style.color
            && last.style.font_size.to_bits() == run.style.font_size.to_bits()
            && last.style.bold == run.style.bold
            && last.style.mono == run.style.mono
            && last.style.underline == run.style.underline;
        if same {
            last.text.push_str(&run.text);
            last.width += run.width;
            return;
        }
    }
    pending.push(run);
}

/// Resolve a link target against the page URL. Returns `None` for empty links
/// and links with schemes the browser does not handle.
pub fn resolve_href(base_url: &str, href: &str) -> Option<String> {
    let trimmed = href.trim();
    if trimmed.is_empty() || trimmed.starts_with("javascript:") {
        return None;
    }
    let base = Url::parse(base_url).ok()?;
    let joined = base.join(trimmed).ok()?;
    match joined.scheme() {
        "http" | "https" | "file" | "about" | "ferrum" => Some(joined.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ApproxMeasurer;

    impl TextMeasurer for ApproxMeasurer {
        fn measure(&self, text: &str, style: &Style) -> f32 {
            text.chars().count() as f32 * style.font_size * 0.6
        }
    }

    #[test]
    fn wraps_text_and_records_links() {
        let html = r#"<html><head><style>body { margin: 0; } p { width: 180px; font-size: 16px; }</style></head><body><p>hello <a href="/next">world</a> again and again</p></body></html>"#;
        let doc = Document::parse(html, "https://example.test/page");
        let mut sheet = Stylesheet::parse("");
        for style_node in doc.find_by_tag("style") {
            sheet.extend(&doc.text_content(style_node));
        }
        let tree = layout_document(&doc, &sheet, 400, &ApproxMeasurer).unwrap();
        let p = &tree.root.children[0].children[0].children[0];
        assert!(p.lines.len() >= 2, "expected wrapped lines, got {:?}", p.lines);
        assert!(tree.links.iter().any(|link| link.href == "https://example.test/next"));
        assert!(p.lines.iter().flat_map(|line| line.runs.iter()).any(|run| run.text.contains("world")));
    }

    #[test]
    fn skips_display_none_and_scripts() {
        let html = r#"<html><head><style>.hidden { display: none; }</style></head><body><div class="hidden">secret</div><script>var x = 1;</script><p>shown</p></body></html>"#;
        let doc = Document::parse(html, "https://example.test/");
        let sheet = Stylesheet::parse(".hidden { display: none; }");
        let tree = layout_document(&doc, &sheet, 500, &ApproxMeasurer).unwrap();
        let all_text: String = tree
            .root
            .children[0]
            .children
            .iter()
            .flat_map(|b| b.lines.iter())
            .flat_map(|l| l.runs.iter())
            .map(|r| r.text.as_str())
            .collect();
        assert!(!all_text.contains("secret"));
        assert!(!all_text.contains("var"));
        assert!(!tree.visible_text().contains("secret"));
        assert!(!tree.visible_text().contains("var"));
        assert!(tree.visible_text().contains("shown"));
    }

    #[test]
    fn centers_auto_margins_and_inline_block_boxes() {
        let html = r#"<html><body><div class="wrap"><span class="pill">Hi</span></div></body></html>"#;
        let css = "body { margin: 0; } .wrap { width: 200px; margin: 0 auto; text-align: center; } .pill { display: inline-block; padding: 4px 10px; }";
        let doc = Document::parse(html, "https://example.test/");
        let sheet = Stylesheet::parse(css);
        let tree = layout_document(&doc, &sheet, 400, &ApproxMeasurer).unwrap();
        fn find<'a>(layout: &'a LayoutBox, tag: &str) -> Option<&'a LayoutBox> {
            if layout.tag == tag {
                return Some(layout);
            }
            layout.children.iter().find_map(|child| find(child, tag))
        }
        let wrap = find(&tree.root, "div").expect("wrap box");
        assert!((wrap.rect.x - 100.0).abs() < 0.01, "wrap x was {}", wrap.rect.x);
        let pill = &wrap.children[0];
        // "Hi" is 2 chars * 16px * 0.6 = 19.2px, plus 20px horizontal padding.
        assert!((pill.rect.width - 39.2).abs() < 0.5, "pill width was {}", pill.rect.width);
        assert!((pill.rect.x - 100.0 - (200.0 - 39.2) / 2.0).abs() < 0.6, "pill x was {}", pill.rect.x);
    }
}
