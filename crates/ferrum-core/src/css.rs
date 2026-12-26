//! A compact CSS parser, selector matcher and cascade used by the engine.
//!
//! The goal is useful real-world coverage, not full CSS: type, class, id and
//! descendant selectors; grouping; inline styles; common typographic, box and
//! colour declarations; and `display: none`.

use crate::dom::{is_block_tag, Document, NodeId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const WHITE: Color = Color::rgb(255, 255, 255);
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const BLUE: Color = Color::rgb(0, 0, 238);
    pub const GREY: Color = Color::rgb(118, 118, 118);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    Block,
    Inline,
    InlineBlock,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhiteSpace {
    Normal,
    Pre,
}

#[derive(Clone, Debug)]
pub struct Style {
    pub color: Color,
    pub background: Option<Color>,
    pub font_size: f32,
    pub bold: bool,
    pub mono: bool,
    pub line_height: f32,
    pub margin_top: f32,
    pub margin_right: f32,
    pub margin_bottom: f32,
    pub margin_left: f32,
    /// True when the horizontal margin was declared as `auto`.
    pub margin_left_auto: bool,
    pub margin_right_auto: bool,
    pub padding_top: f32,
    pub padding_right: f32,
    pub padding_bottom: f32,
    pub padding_left: f32,
    pub border_width: f32,
    pub border_color: Color,
    pub width: Option<f32>,
    pub max_width: Option<f32>,
    pub text_align: TextAlign,
    pub display: Display,
    pub underline: bool,
    pub white_space: WhiteSpace,
    pub border_radius: f32,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            color: Color::BLACK,
            background: None,
            font_size: 16.0,
            bold: false,
            mono: false,
            line_height: 1.45,
            margin_top: 0.0,
            margin_right: 0.0,
            margin_bottom: 0.0,
            margin_left: 0.0,
            margin_left_auto: false,
            margin_right_auto: false,
            padding_top: 0.0,
            padding_right: 0.0,
            padding_bottom: 0.0,
            padding_left: 0.0,
            border_width: 0.0,
            border_color: Color::GREY,
            width: None,
            max_width: None,
            text_align: TextAlign::Left,
            display: Display::Inline,
            underline: false,
            white_space: WhiteSpace::Normal,
            border_radius: 0.0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SimpleSelector {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub universal: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Selector {
    /// Ancestor-to-subject chain. `>` combinators are treated as descendant
    /// combinators, which is deliberately forgiving for real-world pages.
    pub parts: Vec<SimpleSelector>,
    pub specificity: u32,
}

#[derive(Clone, Debug)]
pub struct CssRule {
    pub selector: Selector,
    pub declarations: Vec<(String, String)>,
    pub order: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Stylesheet {
    pub rules: Vec<CssRule>,
}

impl Stylesheet {
    pub fn parse(css: &str) -> Self {
        let mut rules = Vec::new();
        let tokens = strip_comments(css);
        let mut order = 0usize;
        parse_rule_list(&tokens, None, &mut rules, &mut order);
        Stylesheet { rules }
    }

    pub fn extend(&mut self, css: &str) {
        let parsed = Stylesheet::parse(css);
        let base = self.rules.len();
        self.rules.extend(parsed.rules.into_iter().map(|mut rule| {
            rule.order += base;
            rule
        }));
    }
}

fn strip_comments(css: &str) -> String {
    let mut output = String::with_capacity(css.len());
    let chars: Vec<char> = css.chars().collect();
    let mut index = 0usize;
    let mut quote: Option<char> = None;
    while index < chars.len() {
        let ch = chars[index];
        if let Some(active) = quote {
            output.push(ch);
            if ch == active && chars.get(index.wrapping_sub(1)) != Some(&'\\') {
                quote = None;
            }
            index += 1;
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            output.push(ch);
            index += 1;
            continue;
        }
        if ch == '/' && chars.get(index + 1) == Some(&'*') {
            index += 2;
            while index + 1 < chars.len() && !(chars[index] == '*' && chars[index + 1] == '/') {
                index += 1;
            }
            index = (index + 2).min(chars.len());
            continue;
        }
        output.push(ch);
        index += 1;
    }
    output
}

fn parse_rule_list(
    css: &str,
    context_selector: Option<&Selector>,
    rules: &mut Vec<CssRule>,
    order: &mut usize,
) {
    let bytes: Vec<char> = css.chars().collect();
    let mut index = 0usize;
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        if bytes[index] == '@' {
            // Skip at-rules. For @media blocks, inspect the nested rules so
            // responsive rules are not lost entirely.
            let start = index;
            while index < bytes.len() && bytes[index] != '{' && bytes[index] != ';' {
                index += 1;
            }
            if index >= bytes.len() || bytes[index] == ';' {
                index += 1;
                continue;
            }
            let prelude: String = bytes[start..index].iter().collect();
            let block = take_balanced(&bytes, &mut index);
            if prelude.to_ascii_lowercase().starts_with("@media") {
                parse_rule_list(&block, context_selector, rules, order);
            }
            continue;
        }
        let selector_start = index;
        while index < bytes.len() && bytes[index] != '{' {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let selector_text: String = bytes[selector_start..index].iter().collect();
        let body = take_balanced(&bytes, &mut index);
        let declarations = parse_declarations(&body);
        if declarations.is_empty() {
            continue;
        }
        for selector in parse_selector_list(&selector_text) {
            let selector = match context_selector {
                Some(parent) => {
                    let mut parts = parent.parts.clone();
                    parts.extend(selector.parts.clone());
                    let specificity = parent.specificity + selector.specificity;
                    Selector { parts, specificity }
                }
                None => selector,
            };
            rules.push(CssRule {
                selector,
                declarations: declarations.clone(),
                order: *order,
            });
            *order += 1;
        }
    }
}

fn take_balanced(chars: &[char], index: &mut usize) -> String {
    // `chars[*index]` is expected to be `{`.
    let mut depth = 0usize;
    let mut output = String::new();
    while *index < chars.len() {
        let ch = chars[*index];
        *index += 1;
        if ch == '{' {
            depth += 1;
            if depth == 1 {
                continue;
            }
        } else if ch == '}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                break;
            }
        }
        output.push(ch);
    }
    output
}

pub fn parse_declarations(input: &str) -> Vec<(String, String)> {
    let mut declarations = Vec::new();
    for piece in split_declarations(input) {
        let Some((name, value)) = piece.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let mut value = value.trim().to_string();
        if value.to_ascii_lowercase().ends_with("!important") {
            let cut = value.len().saturating_sub("!important".len());
            value = value[..cut].trim().to_string();
        }
        if !name.is_empty() && !value.is_empty() {
            declarations.push((name, value));
        }
    }
    declarations
}

fn split_declarations(input: &str) -> Vec<String> {
    let mut output = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        if let Some(active) = quote {
            current.push(ch);
            if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' => {
                depth += 1;
                current.push(ch);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            ';' if depth == 0 => {
                output.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        output.push(current);
    }
    output
}

fn split_top_level(input: &str, separator: char) -> Vec<String> {
    let mut output = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        if let Some(active) = quote {
            current.push(ch);
            if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' | '[' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            c if c == separator && depth == 0 => output.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    output.push(current);
    output
}

pub fn parse_selector_list(input: &str) -> Vec<Selector> {
    split_top_level(input, ',')
        .into_iter()
        .filter_map(|item| parse_selector(item.trim()))
        .collect()
}

pub fn parse_selector(input: &str) -> Option<Selector> {
    let lower = input.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.contains('[') || lower.contains('+') || lower.contains('~') {
        return None;
    }
    let normalized = lower.replace('>', " ");
    let mut parts = Vec::new();
    for raw_part in normalized.split_whitespace() {
        if raw_part.is_empty() {
            continue;
        }
        // Pseudo-classes are not modelled. Keep :root, drop hover/focus/etc.
        let part_text = if raw_part == ":root" {
            "html"
        } else if raw_part.contains(':') {
            return None;
        } else {
            raw_part
        };
        let simple = parse_simple_selector(part_text)?;
        parts.push(simple);
    }
    if parts.is_empty() {
        return None;
    }
    let mut specificity = 0u32;
    for part in &parts {
        if part.id.is_some() {
            specificity += 100;
        }
        specificity += 10 * part.classes.len() as u32;
        if part.tag.is_some() {
            specificity += 1;
        }
    }
    Some(Selector { parts, specificity })
}

fn parse_simple_selector(input: &str) -> Option<SimpleSelector> {
    let mut selector = SimpleSelector::default();
    let chars: Vec<char> = input.chars().collect();
    let mut index = 0usize;
    // Optional tag or universal selector first.
    let start = index;
    while index < chars.len() && !matches!(chars[index], '.' | '#' | ':' | '[') {
        index += 1;
    }
    let tag: String = chars[start..index].iter().collect();
    if tag == "*" {
        selector.universal = true;
    } else if !tag.is_empty() {
        if !tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return None;
        }
        selector.tag = Some(tag);
    }
    while index < chars.len() {
        let marker = chars[index];
        if marker != '.' && marker != '#' {
            return None;
        }
        index += 1;
        let start = index;
        while index < chars.len() && !matches!(chars[index], '.' | '#' | ':' | '[') {
            index += 1;
        }
        if start == index {
            return None;
        }
        let name: String = chars[start..index].iter().collect();
        if marker == '.' {
            selector.classes.push(name);
        } else {
            selector.id = Some(name);
        }
    }
    if selector.tag.is_none() && selector.id.is_none() && selector.classes.is_empty() && !selector.universal {
        return None;
    }
    Some(selector)
}

fn simple_matches(doc: &Document, node: NodeId, simple: &SimpleSelector) -> bool {
    let Some(element) = doc.element(node) else {
        return false;
    };
    if let Some(tag) = &simple.tag {
        if &element.tag != tag {
            return false;
        }
    }
    if let Some(id) = &simple.id {
        if element.attr("id") != Some(id.as_str()) {
            return false;
        }
    }
    for class in &simple.classes {
        if !element.has_class(class) {
            return false;
        }
    }
    true
}

pub fn selector_matches(doc: &Document, node: NodeId, selector: &Selector) -> bool {
    let Some(last) = selector.parts.last() else {
        return false;
    };
    if !simple_matches(doc, node, last) {
        return false;
    }
    let mut remaining = &selector.parts[..selector.parts.len() - 1];
    let mut current = doc.nodes[node].parent;
    while !remaining.is_empty() {
        let Some(ancestor) = current else {
            return false;
        };
        if simple_matches(doc, ancestor, remaining.last().expect("non-empty")) {
            remaining = &remaining[..remaining.len() - 1];
        }
        current = doc.nodes[ancestor].parent;
    }
    true
}

/// Base style inherited from the parent element.
pub fn root_style() -> Style {
    Style {
        color: Color::BLACK,
        background: None,
        font_size: 16.0,
        bold: false,
        mono: false,
        line_height: 1.45,
        ..Style::default()
    }
}

/// Compute the style for one element from its parent style, stylesheet rules
/// and inline `style` attribute.
pub fn compute_style(
    doc: &Document,
    node: NodeId,
    stylesheet: &Stylesheet,
    parent: &Style,
) -> Style {
    let Some(element) = doc.element(node) else {
        return parent.clone();
    };
    let mut style = parent.clone();
    // Non-inherited properties reset on each element.
    style.background = None;
    style.bold = false;
    style.underline = false;
    style.margin_top = 0.0;
    style.margin_right = 0.0;
    style.margin_bottom = 0.0;
    style.margin_left = 0.0;
    style.margin_left_auto = false;
    style.margin_right_auto = false;
    style.padding_top = 0.0;
    style.padding_right = 0.0;
    style.padding_bottom = 0.0;
    style.padding_left = 0.0;
    style.border_width = 0.0;
    style.border_color = Color::GREY;
    style.width = None;
    style.max_width = None;
    style.display = if is_block_tag(&element.tag) {
        Display::Block
    } else {
        Display::Inline
    };
    style.white_space = WhiteSpace::Normal;
    style.border_radius = 0.0;

    apply_user_agent_defaults(&element.tag, &mut style);

    let mut matched: Vec<(&CssRule, u32)> = stylesheet
        .rules
        .iter()
        .filter(|rule| selector_matches(doc, node, &rule.selector))
        .map(|rule| (rule, rule.selector.specificity * 100_000 + rule.order as u32))
        .collect();
    matched.sort_by_key(|(_, weight)| *weight);
    for (rule, _) in matched {
        apply_declarations(&mut style, &rule.declarations);
    }
    if let Some(inline) = element.attr("style") {
        apply_declarations(&mut style, &parse_declarations(inline));
    }
    style
}

fn apply_user_agent_defaults(tag: &str, style: &mut Style) {
    match tag {
        "html" => {}
        "body" => {
            style.margin_top = 8.0;
            style.margin_right = 8.0;
            style.margin_bottom = 8.0;
            style.margin_left = 8.0;
        }
        "h1" => heading(style, 2.0, 0.67),
        "h2" => heading(style, 1.5, 0.83),
        "h3" => heading(style, 1.17, 1.0),
        "h4" => heading(style, 1.0, 1.33),
        "h5" => heading(style, 0.83, 1.67),
        "h6" => heading(style, 0.67, 2.33),
        "p" => {
            style.margin_top = style.font_size;
            style.margin_bottom = style.font_size;
        }
        "ul" | "ol" => {
            style.margin_top = style.font_size;
            style.margin_bottom = style.font_size;
            style.padding_left = 40.0;
        }
        "blockquote" | "figure" => {
            style.margin_top = style.font_size;
            style.margin_bottom = style.font_size;
            style.margin_left = 40.0;
            style.margin_right = 40.0;
        }
        "pre" => {
            style.margin_top = style.font_size;
            style.margin_bottom = style.font_size;
            style.mono = true;
            style.white_space = WhiteSpace::Pre;
            style.background = Some(Color::rgb(245, 245, 245));
            style.padding_top = 10.0;
            style.padding_bottom = 10.0;
            style.padding_left = 10.0;
            style.padding_right = 10.0;
        }
        "hr" => {
            style.margin_top = 8.0;
            style.margin_bottom = 8.0;
            style.border_width = 1.0;
            style.border_color = Color::rgb(200, 200, 200);
        }
        "a" => {
            style.color = Color::BLUE;
            style.underline = true;
        }
        "strong" | "b" | "th" => style.bold = true,
        "code" | "kbd" | "samp" | "tt" => style.mono = true,
        "small" => style.font_size *= 0.85,
        "big" => style.font_size *= 1.17,
        "center" => style.text_align = TextAlign::Center,
        "button" | "input" | "select" | "textarea" => {
            style.background = Some(Color::rgb(239, 239, 239));
            style.border_width = 1.0;
            style.border_color = Color::rgb(118, 118, 118);
            style.border_radius = 3.0;
            style.padding_top = 5.0;
            style.padding_bottom = 5.0;
            style.padding_left = 9.0;
            style.padding_right = 9.0;
            style.margin_top = 2.0;
            style.margin_bottom = 2.0;
            style.margin_right = 3.0;
        }
        "mark" => style.background = Some(Color::rgb(255, 255, 0)),
        "nav" | "header" | "footer" | "main" | "section" | "article" | "aside" => {}
        _ => {}
    }
}

fn heading(style: &mut Style, scale: f32, margin_em: f32) {
    style.font_size *= scale;
    style.bold = true;
    style.margin_top = style.font_size * margin_em;
    style.margin_bottom = style.font_size * margin_em;
}

pub fn apply_declarations(style: &mut Style, declarations: &[(String, String)]) {
    for (name, raw_value) in declarations {
        let value = raw_value.trim();
        let lower = value.to_ascii_lowercase();
        match name.as_str() {
            "color" => {
                if let Some(color) = parse_color(value) {
                    style.color = color;
                }
            }
            "background" | "background-color" => {
                if lower == "none" || lower == "transparent" {
                    style.background = None;
                } else if let Some(color) = parse_color(value.split_whitespace().next().unwrap_or(""))
                    .or_else(|| extract_color(value))
                {
                    style.background = Some(color);
                }
            }
            "font-size" => {
                if let Some(size) = parse_font_size(value, style.font_size) {
                    style.font_size = size;
                }
            }
            "font-weight" => match lower.as_str() {
                "bold" | "bolder" => style.bold = true,
                "normal" | "lighter" => style.bold = false,
                _ => {
                    if let Ok(weight) = lower.parse::<u32>() {
                        style.bold = weight >= 600;
                    }
                }
            },
            "font-family" => {
                style.mono = lower.contains("mono") || lower.contains("courier") || lower.contains("consolas");
            }
            "font" => apply_font_shorthand(style, &lower),
            "line-height" => {
                if let Some((value, _)) = parse_length(&lower, style.font_size) {
                    if lower.ends_with("px") || lower.ends_with("pt") {
                        style.line_height = (value / style.font_size.max(1.0)).clamp(0.8, 3.0);
                    } else if lower.ends_with('%') {
                        style.line_height = (value / 100.0).clamp(0.8, 3.0);
                    } else if value > 0.0 {
                        style.line_height = value.clamp(0.8, 3.0);
                    }
                }
            }
            "margin" => {
                let (values, autos) = parse_box_values_with_auto(value, style.font_size);
                if values.len() == 4 {
                    style.margin_top = values[0];
                    style.margin_right = values[1];
                    style.margin_bottom = values[2];
                    style.margin_left = values[3];
                    style.margin_right_auto = autos[1];
                    style.margin_left_auto = autos[3];
                }
            }
            "margin-top" => set_length(&lower, style.font_size, &mut style.margin_top),
            "margin-right" => {
                if lower == "auto" {
                    style.margin_right = 0.0;
                    style.margin_right_auto = true;
                } else {
                    style.margin_right_auto = false;
                    set_length(&lower, style.font_size, &mut style.margin_right);
                }
            }
            "margin-bottom" => set_length(&lower, style.font_size, &mut style.margin_bottom),
            "margin-left" => {
                if lower == "auto" {
                    style.margin_left = 0.0;
                    style.margin_left_auto = true;
                } else {
                    style.margin_left_auto = false;
                    set_length(&lower, style.font_size, &mut style.margin_left);
                }
            }
            "padding" => {
                let values = parse_box_values(value, style.font_size);
                if values.len() == 4 {
                    style.padding_top = values[0];
                    style.padding_right = values[1];
                    style.padding_bottom = values[2];
                    style.padding_left = values[3];
                }
            }
            "padding-top" => set_length(&lower, style.font_size, &mut style.padding_top),
            "padding-right" => set_length(&lower, style.font_size, &mut style.padding_right),
            "padding-bottom" => set_length(&lower, style.font_size, &mut style.padding_bottom),
            "padding-left" => set_length(&lower, style.font_size, &mut style.padding_left),
            "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
                let mut width = None;
                let mut color = None;
                for token in value.split_whitespace() {
                    if let Some(parsed) = parse_color(token) {
                        color = Some(parsed);
                    } else if let Some((length, _)) = parse_length(&token.to_ascii_lowercase(), style.font_size) {
                        width = Some(length);
                    }
                }
                if name == "border" || style.border_width == 0.0 {
                    if let Some(width) = width {
                        style.border_width = width;
                    }
                }
                if let Some(color) = color {
                    style.border_color = color;
                }
            }
            "border-width" => set_length(&lower, style.font_size, &mut style.border_width),
            "border-color" => {
                if let Some(color) = parse_color(value) {
                    style.border_color = color;
                }
            }
            "border-radius" => set_length(&lower, style.font_size, &mut style.border_radius),
            "width" => {
                style.width = parse_px_or_em(&lower, style.font_size);
            }
            "max-width" => {
                style.max_width = parse_px_or_em(&lower, style.font_size);
            }
            "text-align" => match lower.as_str() {
                "center" => style.text_align = TextAlign::Center,
                "right" | "end" => style.text_align = TextAlign::Right,
                "left" | "start" | "justify" => style.text_align = TextAlign::Left,
                _ => {}
            },
            "text-decoration" | "text-decoration-line" => {
                if lower.contains("none") {
                    style.underline = false;
                } else if lower.contains("underline") {
                    style.underline = true;
                }
            }
            "display" => {
                style.display = match lower.as_str() {
                    "none" => Display::None,
                    "inline" | "contents" => Display::Inline,
                    "inline-block" | "inline-flex" | "inline-grid" => Display::InlineBlock,
                    _ => Display::Block,
                };
            }
            "white-space" => {
                style.white_space = match lower.as_str() {
                    "pre" | "pre-wrap" | "break-spaces" => WhiteSpace::Pre,
                    _ => WhiteSpace::Normal,
                };
            }
            _ => {}
        }
    }
}

fn set_length(value: &str, font_size: f32, target: &mut f32) {
    if value == "auto" {
        return;
    }
    if let Some((length, _)) = parse_length(value, font_size) {
        *target = length.max(0.0);
    }
}

/// Parse `width` / `max-width` values: pixels or `em` relative to the element
/// font size. Percentages and `auto` are not resolved here and return `None`.
fn parse_px_or_em(value: &str, font_size: f32) -> Option<f32> {
    let (length, unit) = parse_length(value, font_size)?;
    match unit {
        "px" => Some(length.max(0.0)),
        _ => None,
    }
}

/// Apply the `font` shorthand, e.g. `bold 16px/1.6 system-ui, sans-serif`.
/// The value is expected to be lowercase.
fn apply_font_shorthand(style: &mut Style, value: &str) {
    let mut bold = false;
    let mut size: Option<f32> = None;
    let mut line_height: Option<f32> = None;
    for token in value.split_whitespace() {
        if token == "bold" || token == "bolder" {
            bold = true;
            continue;
        }
        if token == "normal" || token == "lighter" || token == "italic" || token == "oblique" || token == "small-caps" {
            continue;
        }
        if token.chars().all(|c| c.is_ascii_digit()) {
            bold = token.parse::<u32>().map(|weight| weight >= 600).unwrap_or(false);
            continue;
        }
        let (size_part, line_part) = match token.split_once('/') {
            Some((size_part, line_part)) => (size_part, Some(line_part)),
            None => (token, None),
        };
        if let Some(parsed) = parse_font_size(size_part, style.font_size) {
            size = Some(parsed);
            if let Some(line_part) = line_part {
                line_height = parse_line_height(line_part, parsed);
            }
            break;
        }
    }
    style.mono = value.contains("mono") || value.contains("courier") || value.contains("consolas");
    style.bold = bold;
    if let Some(size) = size {
        style.font_size = size;
    }
    if let Some(line_height) = line_height {
        style.line_height = line_height;
    }
}

fn parse_line_height(value: &str, font_size: f32) -> Option<f32> {
    if let Ok(number) = value.trim().parse::<f32>() {
        return (number > 0.0).then(|| number.clamp(0.8, 3.0));
    }
    if let Some(number) = value.trim().strip_suffix('%') {
        return number
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|number| *number > 0.0)
            .map(|number| (number / 100.0).clamp(0.8, 3.0));
    }
    if let Some(number) = value.trim().strip_suffix("px") {
        return number
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|number| *number > 0.0)
            .map(|number| (number / font_size.max(1.0)).clamp(0.8, 3.0));
    }
    None
}

fn parse_font_size(value: &str, parent: f32) -> Option<f32> {
    let lower = value.trim().to_ascii_lowercase();
    match lower.as_str() {
        "xx-small" => return Some(9.0),
        "x-small" => return Some(10.0),
        "small" => return Some(13.0),
        "medium" => return Some(16.0),
        "large" => return Some(18.0),
        "x-large" => return Some(24.0),
        "xx-large" => return Some(32.0),
        "smaller" => return Some(parent * 0.85),
        "larger" => return Some(parent * 1.2),
        _ => {}
    }
    if let Some(number) = lower.strip_suffix("rem") {
        return number.trim().parse::<f32>().ok().map(|v| (v * 16.0).clamp(4.0, 200.0));
    }
    if let Some(number) = lower.strip_suffix("em") {
        return number.trim().parse::<f32>().ok().map(|v| (v * parent).clamp(4.0, 200.0));
    }
    if let Some(number) = lower.strip_suffix('%') {
        return number.trim().parse::<f32>().ok().map(|v| (v / 100.0 * parent).clamp(4.0, 200.0));
    }
    if let Some(number) = lower.strip_suffix("pt") {
        return number.trim().parse::<f32>().ok().map(|v| (v * 1.3333).clamp(4.0, 200.0));
    }
    lower
        .strip_suffix("px")
        .and_then(|number| number.trim().parse::<f32>().ok())
        .map(|v| v.clamp(4.0, 200.0))
}

/// Returns (number, unit) where unit is `px`, `em`, `%` or empty.
fn parse_length(value: &str, font_size: f32) -> Option<(f32, &'static str)> {
    let lower = value.trim().to_ascii_lowercase();
    if lower == "auto" {
        return Some((0.0, "auto"));
    }
    if lower == "thin" {
        return Some((1.0, "px"));
    }
    if lower == "medium" {
        return Some((3.0, "px"));
    }
    if lower == "thick" {
        return Some((5.0, "px"));
    }
    if let Some(number) = lower.strip_suffix("px") {
        return number.trim().parse::<f32>().ok().map(|v| (v, "px"));
    }
    if let Some(number) = lower.strip_suffix("pt") {
        return number.trim().parse::<f32>().ok().map(|v| (v * 1.3333, "px"));
    }
    if let Some(number) = lower.strip_suffix("rem") {
        return number.trim().parse::<f32>().ok().map(|v| (v * 16.0, "px"));
    }
    if let Some(number) = lower.strip_suffix("em") {
        return number.trim().parse::<f32>().ok().map(|v| (v * font_size, "px"));
    }
    if let Some(number) = lower.strip_suffix('%') {
        // Box percentages are resolved later only for padding/margin; treat
        // them against the element font size as a safe approximation.
        return number
            .trim()
            .parse::<f32>()
            .ok()
            .map(|v| (v / 100.0 * font_size, "%"));
    }
    lower.parse::<f32>().ok().map(|v| (v, "px"))
}

fn parse_box_values(value: &str, font_size: f32) -> Vec<f32> {
    parse_box_values_with_auto(value, font_size).0
}

/// Parse a 1-to-4 value box shorthand (margin or padding). Returns the four
/// lengths (top, right, bottom, left) and a per-side `auto` flag.
fn parse_box_values_with_auto(value: &str, font_size: f32) -> (Vec<f32>, [bool; 4]) {
    let mut values = Vec::new();
    let mut autos = Vec::new();
    for token in value.split_whitespace() {
        if token.eq_ignore_ascii_case("auto") {
            values.push(0.0);
            autos.push(true);
        } else {
            values.push(parse_length(token, font_size).map(|(v, _)| v.max(0.0)).unwrap_or(0.0));
            autos.push(false);
        }
    }
    let expanded = |v: &[f32], a: &[bool]| -> (Vec<f32>, [bool; 4]) {
        let out = match v {
            [all] => vec![*all, *all, *all, *all],
            [vertical, horizontal] => vec![*vertical, *horizontal, *vertical, *horizontal],
            [top, horizontal, bottom] => vec![*top, *horizontal, *bottom, *horizontal],
            [top, right, bottom, left, ..] => vec![*top, *right, *bottom, *left],
            _ => return (Vec::new(), [false; 4]),
        };
        let auto_out = match a {
            [all] => [*all, *all, *all, *all],
            [vertical, horizontal] => [*vertical, *horizontal, *vertical, *horizontal],
            [top, horizontal, bottom] => [*top, *horizontal, *bottom, *horizontal],
            [top, right, bottom, left, ..] => [*top, *right, *bottom, *left],
            _ => [false; 4],
        };
        (out, auto_out)
    };
    expanded(&values, &autos)
}


pub fn parse_color(value: &str) -> Option<Color> {
    let text = value.trim().to_ascii_lowercase();
    if text.is_empty() {
        return None;
    }
    if let Some(hex) = text.strip_prefix('#') {
        return match hex.len() {
            3 | 4 => {
                let digits: Vec<u8> = hex
                    .chars()
                    .map(|c: char| c.to_digit(16).map(|d| (d * 17) as u8))
                    .collect::<Option<Vec<u8>>>()?;
                Some(Color {
                    r: digits[0],
                    g: digits[1],
                    b: digits[2],
                    a: digits.get(3).copied().unwrap_or(255),
                })
            }
            6 | 8 => {
                let digits: Vec<u8> = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
                    .collect::<Option<Vec<u8>>>()?;
                Some(Color {
                    r: digits[0],
                    g: digits[1],
                    b: digits[2],
                    a: digits.get(3).copied().unwrap_or(255),
                })
            }
            _ => None,
        };
    }
    if let Some(inner) = text.strip_prefix("rgba(").or_else(|| text.strip_prefix("rgb(")) {
        let inner = inner.strip_suffix(')')?;
        let parts: Vec<f32> = inner
            .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
            .filter(|part| !part.is_empty())
            .filter_map(|part| part.trim().parse::<f32>().ok())
            .collect();
        if parts.len() >= 3 {
            let channel = |value: f32| {
                if value <= 1.0 && value >= 0.0 && !text.contains('%') && inner.contains('.') {
                    (value * 255.0).round() as u8
                } else if inner.contains('%') {
                    (value / 100.0 * 255.0).round() as u8
                } else {
                    value.clamp(0.0, 255.0) as u8
                }
            };
            let alpha = if parts.len() >= 4 {
                let a = parts[3];
                if a <= 1.0 { (a * 255.0).round() as u8 } else { a.clamp(0.0, 255.0) as u8 }
            } else {
                255
            };
            return Some(Color {
                r: channel(parts[0]),
                g: channel(parts[1]),
                b: channel(parts[2]),
                a: alpha,
            });
        }
        return None;
    }
    if text == "transparent" {
        return Some(Color { r: 0, g: 0, b: 0, a: 0 });
    }
    let named = match text.as_str() {
        "black" => (0, 0, 0),
        "white" => (255, 255, 255),
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "orange" => (255, 165, 0),
        "purple" => (128, 0, 128),
        "pink" => (255, 192, 203),
        "gray" | "grey" => (128, 128, 128),
        "silver" => (192, 192, 192),
        "maroon" => (128, 0, 0),
        "navy" => (0, 0, 128),
        "teal" => (0, 128, 128),
        "aqua" | "cyan" => (0, 255, 255),
        "lime" => (0, 255, 0),
        "olive" => (128, 128, 0),
        "fuchsia" | "magenta" => (255, 0, 255),
        "brown" => (165, 42, 42),
        "gold" => (255, 215, 0),
        "indigo" => (75, 0, 130),
        "violet" => (238, 130, 238),
        "coral" => (255, 127, 80),
        "tomato" => (255, 99, 71),
        "crimson" => (220, 20, 60),
        "salmon" => (250, 128, 114),
        "khaki" => (240, 230, 140),
        "beige" => (245, 245, 220),
        "ivory" => (255, 255, 240),
        "lavender" => (230, 230, 250),
        "turquoise" => (64, 224, 208),
        "skyblue" => (135, 206, 235),
        "steelblue" => (70, 130, 180),
        "royalblue" => (65, 105, 225),
        "dodgerblue" => (30, 144, 255),
        "forestgreen" => (34, 139, 34),
        "seagreen" => (46, 139, 87),
        "darkgreen" => (0, 100, 0),
        "darkblue" => (0, 0, 139),
        "darkred" => (139, 0, 0),
        "darkgray" | "darkgrey" => (169, 169, 169),
        "lightgray" | "lightgrey" => (211, 211, 211),
        "whitesmoke" => (245, 245, 245),
        "gainsboro" => (220, 220, 220),
        "lightblue" => (173, 216, 230),
        "lightgreen" => (144, 238, 144),
        "lightyellow" => (255, 255, 224),
        "lightpink" => (255, 182, 193),
        "midnightblue" => (25, 25, 112),
        "slategray" | "slategrey" => (112, 128, 144),
        "darkslategray" | "darkslategrey" => (47, 79, 79),
        "whitesmoke " => (245, 245, 245),
        _ => return None,
    };
    Some(Color::rgb(named.0, named.1, named.2))
}

fn extract_color(value: &str) -> Option<Color> {
    let lower = value.to_ascii_lowercase();
    if let Some(start) = lower.find("rgb") {
        let end = lower[start..].find(')')? + start + 1;
        return parse_color(&lower[start..end]);
    }
    for token in lower.split_whitespace().rev() {
        if let Some(color) = parse_color(token.trim_matches(|c| c == ',')) {
            return Some(color);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_colors() {
        assert_eq!(parse_color("#00ff00"), Some(Color::rgb(0, 255, 0)));
        assert_eq!(parse_color("#abc"), Some(Color::rgb(170, 187, 204)));
        assert_eq!(parse_color("rgb(10, 20, 30)"), Some(Color::rgb(10, 20, 30)));
    }

    #[test]
    fn parses_and_matches_selectors() {
        let doc = Document::parse(r#"<div class="card"><p id="lead" class="big">Hi</p></div>"#, "file:///test.html");
        let selector = parse_selector("div.card p.big").unwrap();
        let p = doc.find_first("p").unwrap();
        assert!(selector_matches(&doc, p, &selector));
        assert_eq!(selector.specificity, 22);
        let lead = parse_selector("#lead").unwrap();
        assert!(selector_matches(&doc, p, &lead));
        assert!(!selector_matches(&doc, doc.find_first("div").unwrap(), &lead));
    }

    #[test]
    fn computes_inline_and_rule_styles() {
        let doc = Document::parse(
            r#"<html><head><style>p { color: #123456; margin: 2px 4px; } .x { font-weight: bold; }</style></head><body><p class="x" style="font-size: 20px">Hi</p></body></html>"#,
            "file:///test.html",
        );
        let sheet = Stylesheet::parse("p { color: #123456; margin: 2px 4px; } .x { font-weight: bold; }");
        let p = doc.find_first("p").unwrap();
        let style = compute_style(&doc, p, &sheet, &root_style());
        assert_eq!(style.color, Color::rgb(0x12, 0x34, 0x56));
        assert!(style.bold);
        assert_eq!(style.font_size, 20.0);
        assert_eq!(style.margin_top, 2.0);
        assert_eq!(style.margin_right, 4.0);
    }

    #[test]
    fn parses_font_shorthand_inline_block_and_auto_margins() {
        let mut style = Style::default();
        apply_declarations(
            &mut style,
            &parse_declarations("font: bold 16px/1.6 system-ui, sans-serif; max-width: 26em; margin: 0 auto; display: inline-block"),
        );
        assert!(style.bold);
        assert_eq!(style.font_size, 16.0);
        assert!((style.line_height - 1.6).abs() < 0.001);
        assert!(!style.mono);
        assert_eq!(style.max_width, Some(416.0));
        assert!(style.margin_left_auto && style.margin_right_auto);
        assert_eq!(style.display, Display::InlineBlock);

        let mut single = Style::default();
        apply_declarations(&mut single, &parse_declarations("margin: auto"));
        assert!(single.margin_left_auto && single.margin_right_auto);
    }
}
