//! A small arena DOM built from html5ever's error-tolerant parse tree.

use ego_tree::NodeRef;
use scraper::node::Node as ScraperNode;
use scraper::Html;

pub type NodeId = usize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementData {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
}

impl ElementData {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.attr("class")
            .map(|value| value.split_whitespace().any(|item| item == class))
            .unwrap_or(false)
    }
}

#[derive(Clone, Debug)]
pub enum NodeKind {
    Document,
    Doctype(String),
    Element(ElementData),
    Text(String),
    Comment(String),
    ProcessingInstruction(String),
}

#[derive(Clone, Debug)]
pub struct DomNode {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub kind: NodeKind,
}

/// An arena DOM. Node ids are stable indexes into `nodes`.
#[derive(Clone, Debug)]
pub struct Document {
    pub url: String,
    pub nodes: Vec<DomNode>,
    pub root: NodeId,
}

impl Document {
    pub fn parse(html: &str, url: &str) -> Self {
        let parsed = Html::parse_document(html);
        let mut document = Document {
            url: url.to_string(),
            nodes: Vec::new(),
            root: 0,
        };
        let mut next_id = 0usize;
        let root = document.copy_node(parsed.tree.root(), None, &mut next_id);
        document.root = root;
        document
    }

    fn copy_node(
        &mut self,
        node: NodeRef<'_, ScraperNode>,
        parent: Option<NodeId>,
        next_id: &mut NodeId,
    ) -> NodeId {
        let id = *next_id;
        *next_id += 1;
        let kind = match node.value() {
            ScraperNode::Document => NodeKind::Document,
            ScraperNode::Doctype(doctype) => NodeKind::Doctype(doctype.name().to_string()),
            ScraperNode::Fragment => NodeKind::Document,
            ScraperNode::Element(element) => NodeKind::Element(ElementData {
                tag: element.name().to_ascii_lowercase(),
                attrs: element
                    .attrs()
                    .map(|(key, value)| (key.to_string(), value.to_string()))
                    .collect(),
            }),
            ScraperNode::Text(text) => NodeKind::Text(text.text.to_string()),
            ScraperNode::Comment(text) => NodeKind::Comment(text.comment.to_string()),
            ScraperNode::ProcessingInstruction(text) => NodeKind::ProcessingInstruction(format!(
                "{} {}",
                text.target, text.data
            )), 
        };
        self.nodes.push(DomNode {
            id,
            parent,
            children: Vec::new(),
            kind,
        });
        let mut children = Vec::new();
        for child in node.children() {
            let child_id = self.copy_node(child, Some(id), next_id);
            children.push(child_id);
        }
        self.nodes[id].children = children;
        id
    }

    pub fn element(&self, id: NodeId) -> Option<&ElementData> {
        match &self.nodes.get(id)?.kind {
            NodeKind::Element(element) => Some(element),
            _ => None,
        }
    }

    pub fn tag(&self, id: NodeId) -> Option<&str> {
        self.element(id).map(|element| element.tag.as_str())
    }

    pub fn attr(&self, id: NodeId, name: &str) -> Option<&str> {
        self.element(id).and_then(|element| element.attr(name))
    }

    /// Concatenate the text below a node, with single spaces between runs.
    pub fn text_content(&self, id: NodeId) -> String {
        let mut output = String::new();
        self.collect_text(id, &mut output);
        collapse_whitespace(&output)
    }

    fn collect_text(&self, id: NodeId, output: &mut String) {
        match &self.nodes[id].kind {
            NodeKind::Text(text) => output.push_str(text),
            _ => {
                for &child in &self.nodes[id].children {
                    self.collect_text(child, output);
                    if matches!(self.nodes[child].kind, NodeKind::Text(_)) {
                        output.push(' ');
                    }
                }
            }
        }
    }

    pub fn find_first(&self, tag: &str) -> Option<NodeId> {
        self.nodes
            .iter()
            .find(|node| matches!(&node.kind, NodeKind::Element(element) if element.tag == tag))
            .map(|node| node.id)
    }

    pub fn find_by_tag(&self, tag: &str) -> Vec<NodeId> {
        self.nodes
            .iter()
            .filter(|node| matches!(&node.kind, NodeKind::Element(element) if element.tag == tag))
            .map(|node| node.id)
            .collect()
    }

    pub fn get_element_by_id(&self, id: &str) -> Option<NodeId> {
        self.nodes.iter().find_map(|node| match &node.kind {
            NodeKind::Element(element) if element.attr("id") == Some(id) => Some(node.id),
            _ => None,
        })
    }

    pub fn title(&self) -> Option<String> {
        let title = self.find_first("title")?;
        let text = self.text_content(title);
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }

    /// Text of the body, with block elements separated by newlines.
    pub fn body_text(&self) -> String {
        let mut output = String::new();
        if let Some(body) = self.find_first("body") {
            self.collect_body_text(body, &mut output);
        }
        let lines: Vec<&str> = output
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        lines.join("\n")
    }

    fn collect_body_text(&self, id: NodeId, output: &mut String) {
        match &self.nodes[id].kind {
            NodeKind::Text(text) => output.push_str(text),
            NodeKind::Element(element) => {
                if is_skipped_tag(&element.tag) {
                    return;
                }
                if element.tag == "br" {
                    output.push('\n');
                    return;
                }
                let block = is_block_tag(&element.tag);
                if block {
                    output.push('\n');
                }
                for &child in &self.nodes[id].children {
                    self.collect_body_text(child, output);
                }
                if block {
                    output.push('\n');
                }
            }
            _ => {}
        }
    }

    /// Depth-first list of elements in document order.
    pub fn elements(&self) -> Vec<NodeId> {
        self.nodes
            .iter()
            .filter_map(|node| match node.kind {
                NodeKind::Element(_) => Some(node.id),
                _ => None,
            })
            .collect()
    }

    /// Find the nearest ancestor with the given tag, including `id` itself.
    pub fn closest_tag(&self, id: NodeId, tag: &str) -> Option<NodeId> {
        let mut current = Some(id);
        while let Some(node_id) = current {
            if self.tag(node_id) == Some(tag) {
                return Some(node_id);
            }
            current = self.nodes[node_id].parent;
        }
        None
    }

    /// Serialize the body back to HTML. Used for tests and diagnostics.
    pub fn body_html(&self) -> String {
        match self.find_first("body") {
            Some(body) => self.outer_html(body),
            None => self.outer_html(self.root),
        }
    }

    pub fn outer_html(&self, id: NodeId) -> String {
        match &self.nodes[id].kind {
            NodeKind::Text(text) => escape_html(text),
            NodeKind::Comment(text) => format!("<!--{text}-->"),
            NodeKind::Element(element) => {
                let mut output = format!("<{}", element.tag);
                for (key, value) in &element.attrs {
                    output.push_str(&format!(" {key}=\"{}\"", escape_attr(value)));
                }
                output.push('>');
                if !is_void_tag(&element.tag) {
                    for &child in &self.nodes[id].children {
                        output.push_str(&self.outer_html(child));
                    }
                    output.push_str(&format!("</{}>", element.tag));
                }
                output
            }
            NodeKind::Document => self
                .nodes[id]
                .children
                .iter()
                .map(|&child| self.outer_html(child))
                .collect(),
            NodeKind::Doctype(name) => format!("<!DOCTYPE {name}>"),
            NodeKind::ProcessingInstruction(text) => format!("<?{text}>"),
        }
    }
}

pub fn is_void_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta"
            | "param" | "source" | "track" | "wbr"
    )
}

pub fn is_skipped_tag(tag: &str) -> bool {
    matches!(
        tag,
        "head" | "script" | "style" | "title" | "meta" | "link" | "base" | "noscript"
            | "template" | "svg" | "canvas" | "iframe" | "object" | "embed"
    )
}

pub fn is_block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "html" | "body" | "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul"
            | "ol" | "li" | "dl" | "dt" | "dd" | "header" | "footer" | "main" | "nav"
            | "section" | "article" | "aside" | "figure" | "figcaption" | "blockquote" | "pre"
            | "table" | "thead" | "tbody" | "tfoot" | "tr" | "form" | "fieldset" | "legend"
            | "address" | "hr" | "details" | "summary" | "center"
    )
}

pub fn collapse_whitespace(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut pending_space = false;
    for ch in input.chars() {
        if ch.is_whitespace() {
            pending_space = !output.is_empty();
        } else {
            if pending_space {
                output.push(' ');
                pending_space = false;
            }
            output.push(ch);
        }
    }
    output.trim().to_string()
}

pub fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attr(input: &str) -> String {
    escape_html(input).replace('"', "&quot;")
}
