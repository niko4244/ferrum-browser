//! Page loader: fetch, parse, cascade, run scripts, lay out and paint.

use crate::css::Stylesheet;
use crate::dom::{escape_html, Document, NodeId};
use crate::error::BrowserError;
use crate::js;
use crate::layout::{layout_document, resolve_href, LinkArea};
use crate::render::{paint_tree, FontSet};
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE};
use std::path::PathBuf;
use std::time::Duration;
use url::Url;

#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// Viewport width in CSS pixels.
    pub width: u32,
    /// Lower bound for rendered image height (the visible viewport).
    pub min_height: u32,
    /// Upper bound for rendered full-page height.
    pub max_height: u32,
    pub user_agent: String,
    pub timeout: Duration,
    /// Maximum response body kept for a page or subresource.
    pub max_bytes: usize,
    pub enable_js: bool,
    pub font_dir: Option<PathBuf>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            min_height: 640,
            max_height: 12_000,
            user_agent: format!(
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Ferrum/{}",
                env!("CARGO_PKG_VERSION")
            ),
            timeout: Duration::from_secs(25),
            max_bytes: 4 * 1024 * 1024,
            enable_js: true,
            font_dir: None,
        }
    }
}

/// A fully loaded and painted page. `pixels` is RGBA8, row-major, top-down.
#[derive(Clone, Debug)]
pub struct Page {
    pub url: String,
    pub final_url: String,
    pub title: String,
    pub status: u16,
    pub html: String,
    pub text: String,
    pub console: Vec<String>,
    pub links: Vec<LinkArea>,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Page {
    pub fn save_png(&self, path: impl AsRef<std::path::Path>) -> Result<(), BrowserError> {
        let image = image::RgbaImage::from_raw(self.width, self.height, self.pixels.clone())
            .ok_or_else(|| BrowserError::new("rendered pixel buffer has an invalid size"))?;
        image.save(path)?;
        Ok(())
    }

    /// Return the link under a point in page pixels.
    pub fn link_at(&self, x: f32, y: f32) -> Option<&str> {
        self.links
            .iter()
            .rev()
            .find(|link| link.contains(x, y))
            .map(|link| link.href.as_str())
    }
}

pub struct Engine {
    config: EngineConfig,
    client: Client,
    fonts: FontSet,
}

impl Engine {
    pub fn new(config: EngineConfig) -> Result<Self, BrowserError> {
        let client = Client::builder()
            .user_agent(&config.user_agent)
            .timeout(config.timeout)
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()?;
        let fonts = match &config.font_dir {
            Some(directory) => FontSet::load_from(directory)?,
            None => FontSet::load_default()?,
        };
        Ok(Self {
            config,
            client,
            fonts,
        })
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    pub fn width(&self) -> u32 {
        self.config.width
    }

    pub fn set_viewport_width(&mut self, width: u32) {
        self.config.width = width.clamp(320, 3840);
    }

    /// Convert address-bar input into a URL or a search query URL.
    pub fn normalize_input(&self, input: &str) -> String {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return "ferrum://newtab".to_string();
        }
        if trimmed.starts_with("ferrum://") || trimmed == "about:blank" || trimmed == "about:home" {
            return if trimmed == "about:home" {
                "ferrum://newtab".to_string()
            } else {
                trimmed.to_string()
            };
        }
        if let Ok(url) = Url::parse(trimmed) {
            if matches!(url.scheme(), "http" | "https" | "file" | "about") {
                return url.to_string();
            }
            if trimmed.contains("://") {
                return url.to_string();
            }
        }
        if let Some(path) = input_to_file_url(trimmed) {
            return path;
        }
        let looks_like_host = !trimmed.contains(char::is_whitespace)
            && (trimmed.contains('.') || trimmed.starts_with("localhost") || trimmed.starts_with("127.0.0.1"));
        if looks_like_host {
            let candidate = if trimmed.starts_with("localhost") || trimmed.starts_with("127.0.0.1") {
                format!("http://{trimmed}")
            } else {
                format!("https://{trimmed}")
            };
            return Url::parse(&candidate)
                .map(|url| url.to_string())
                .unwrap_or(candidate);
        }
        let mut search = Url::parse("https://html.duckduckgo.com/html/").expect("valid static URL");
        search.query_pairs_mut().append_pair("q", trimmed);
        search.to_string()
    }

    /// Load and render a page. Network and scheme failures become a rendered
    /// error page, so this method always returns a `Page`.
    pub fn navigate(&self, input: &str) -> Page {
        let target = self.normalize_input(input);
        match self.load_url(&target, 2) {
            Ok(page) => page,
            Err(error) => self.error_page(&target, None, &error.to_string()),
        }
    }

    /// Render HTML that is already in memory. Stylesheets and scripts are
    /// still resolved against `url` (use `ferrum://offline` for pure offline
    /// rendering; external subresources with unsupported schemes are skipped).
    pub fn render_html(&self, url: &str, html: &str, status: u16) -> Page {
        match self.build_page(url, html.to_string(), status, 0) {
            Ok(page) => page,
            Err(error) => self.error_page(url, Some(status), &error.to_string()),
        }
    }

    /// Build a rendered error page.
    pub fn error_page(&self, url: &str, status: Option<u16>, message: &str) -> Page {
        let heading = match status {
            Some(code) => format!("HTTP {code}"),
            None => "This page could not be opened".to_string(),
        };
        let title = match status {
            Some(code) => format!("HTTP {code}"),
            None => "Cannot open page".to_string(),
        };
        let html = format!(
            r#"<!doctype html><html><head><meta charset="utf-8"><title>{title}</title><style>
html,body{{margin:0;height:100%;font-family:sans-serif;background:#f6f7f9;color:#202124}}
.wrap{{max-width:660px;margin:0 auto;padding:72px 28px}}
.badge{{display:inline-block;background:#e8f0fe;color:#1a73e8;font-weight:bold;font-size:13px;padding:6px 12px;border-radius:14px;letter-spacing:.4px}}
h1{{font-size:34px;line-height:1.2;margin:22px 0 12px;color:#202124}}
p{{font-size:17px;line-height:1.55;color:#4a4f57}}
code{{font-family:monospace;font-size:14px;background:#e9ecef;padding:3px 6px;border-radius:4px;word-break:break-all}}
.tip{{margin-top:28px;padding:16px 18px;background:#fff;border:1px solid #dadce0;border-radius:10px;font-size:15px;line-height:1.5}}
a{{color:#1a73e8}}
</style></head><body><div class="wrap"><span class="badge">FERRUM</span><h1>{heading}</h1>
<p>{message}</p><p><code>{url}</code></p>
<div class="tip"><b>Check the address</b> and your connection, then try again. Ferrum is an early-stage Rust browser, so some sites need features it does not have yet.</div>
</div></body></html>"#,
            title = escape_html(&title),
            heading = escape_html(&heading),
            message = escape_html(message),
            url = escape_html(url),
        );
        // Error pages are offline: do not fetch their subresources.
        let base = "ferrum://error".to_string();
        let mut page = self
            .build_page(&base, html, status.unwrap_or(0), 0)
            .unwrap_or_else(|_| Page {
                url: base.clone(),
                final_url: base.clone(),
                title: title.clone(),
                status: status.unwrap_or(0),
                html: String::new(),
                text: message.to_string(),
                console: Vec::new(),
                links: Vec::new(),
                width: self.config.width,
                height: self.config.min_height,
                pixels: vec![246; self.config.width as usize * self.config.min_height as usize * 4],
            });
        page.url = url.to_string();
        page.final_url = url.to_string();
        page.title = title;
        page.status = status.unwrap_or(0);
        page
    }

    fn load_url(&self, target: &str, js_redirects_left: usize) -> Result<Page, BrowserError> {
        if matches!(target, "ferrum://newtab" | "about:blank" | "ferrum://error") {
            let html = if target == "about:blank" {
                "<!doctype html><html><head><title>about:blank</title></head><body></body></html>".to_string()
            } else {
                new_tab_html()
            };
            let page_url = if target == "about:blank" {
                "about:blank"
            } else {
                "ferrum://newtab"
            };
            return self.load_html_at(page_url, html, 200, js_redirects_left);
        }
        let url = Url::parse(target)?;
        match url.scheme() {
            "http" | "https" | "file" => {}
            other => return Err(BrowserError::new(format!("Ferrum cannot open this link type: {other}"))),
        }
        let fetched = self.fetch(&url, self.config.max_bytes)?;
        if fetched.status >= 400 {
            return Ok(self.error_page(
                fetched.final_url.as_str(),
                Some(fetched.status),
                &format!("The server answered with status {}.", fetched.status),
            ));
        }
        let content_type = fetched.content_type.to_ascii_lowercase();
        let body = if content_type.contains("text/html")
            || content_type.contains("application/xhtml")
            || content_type.is_empty()
            || fetched.body.trim_start().starts_with('<')
        {
            fetched.body
        } else if content_type.contains("text/plain") {
            format!(
                "<!doctype html><html><head><title>{}</title></head><body><pre>{}</pre></body></html>",
                escape_html(fetched.final_url.as_str()),
                escape_html(&fetched.body)
            )
        } else if content_type.contains("json") {
            format!(
                "<!doctype html><html><head><title>{}</title></head><body><pre>{}</pre></body></html>",
                escape_html(fetched.final_url.as_str()),
                escape_html(&fetched.body)
            )
        } else {
            format!(
                "<!doctype html><html><head><title>{}</title></head><body><h1>Unsupported content</h1><p>Ferrum does not render <code>{}</code> yet.</p></body></html>",
                escape_html(fetched.final_url.as_str()),
                escape_html(&content_type)
            )
        };
        self.load_html_at(&fetched.final_url, body, fetched.status, js_redirects_left)
    }

    fn load_html_at(
        &self,
        url: &str,
        html: String,
        status: u16,
        js_redirects_left: usize,
    ) -> Result<Page, BrowserError> {
        let page = self.build_page(url, html, status, js_redirects_left)?;
        if page.final_url != url && js_redirects_left > 0 {
            // A script requested navigation. Guard against redirect loops.
            return self.load_url(&page.final_url, js_redirects_left - 1);
        }
        Ok(page)
    }

    fn fetch(&self, url: &Url, max_bytes: usize) -> Result<Fetched, BrowserError> {
        if url.scheme() == "file" {
            let path = url
                .to_file_path()
                .map_err(|_| BrowserError::new("invalid file URL"))?;
            let metadata = std::fs::metadata(&path)
                .map_err(|error| BrowserError::new(format!("cannot read {}: {error}", path.display())))?;
            if metadata.is_dir() {
                let index = path.join("index.html");
                if index.is_file() {
                    return self.fetch(&Url::from_file_path(index).map_err(|_| BrowserError::new("invalid file path"))?, max_bytes);
                }
                return Err(BrowserError::new("this file URL points to a directory without index.html"));
            }
            let bytes = std::fs::read(&path)?;
            let content_type = match path.extension().and_then(|ext| ext.to_str()).unwrap_or("") {
                "html" | "htm" | "xhtml" => "text/html",
                "css" => "text/css",
                "js" | "mjs" => "text/javascript",
                "json" => "application/json",
                "txt" => "text/plain",
                _ => "application/octet-stream",
            }
            .to_string();
            return Ok(Fetched {
                final_url: url.to_string(),
                status: 200,
                body: String::from_utf8_lossy(&bytes[..bytes.len().min(max_bytes)]).to_string(),
                content_type,
            });
        }
        let response = self
            .client
            .get(url.clone())
            .header(ACCEPT, "text/html,application/xhtml+xml,application/xml;q=0.9,text/plain;q=0.8,*/*;q=0.5")
            .header(ACCEPT_LANGUAGE, "en-US,en;q=0.8")
            .send()
            .map_err(|error| BrowserError::new(describe_reqwest_error(&error)))?;
        let status = response.status().as_u16();
        let final_url = response.url().to_string();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        let bytes = response
            .bytes()
            .map_err(|error| BrowserError::new(describe_reqwest_error(&error)))?;
        let kept = &bytes[..bytes.len().min(max_bytes)];
        Ok(Fetched {
            final_url,
            status,
            body: String::from_utf8_lossy(kept).to_string(),
            content_type,
        })
    }

    fn fetch_subresource(&self, url: &str, max_bytes: usize) -> Option<String> {
        if url.starts_with("ferrum://") || url.starts_with("about:") {
            return None;
        }
        let parsed = Url::parse(url).ok()?;
        if !matches!(parsed.scheme(), "http" | "https" | "file") {
            return None;
        }
        let fetched = self.fetch(&parsed, max_bytes).ok()?;
        if fetched.status >= 400 {
            return None;
        }
        Some(fetched.body)
    }

    fn build_page(
        &self,
        url: &str,
        html: String,
        status: u16,
        js_redirects_left: usize,
    ) -> Result<Page, BrowserError> {
        let mut doc = Document::parse(&html, url);
        let base_url = effective_base_url(&doc, url);
        let mut console: Vec<String> = Vec::new();

        let stylesheet = self.collect_styles(&doc, &base_url);
        let scripts = if self.config.enable_js {
            self.collect_scripts(&doc, &base_url)
        } else {
            Vec::new()
        };

        let mut js_title: Option<String> = None;
        let mut js_location: Option<String> = None;
        if self.config.enable_js && !scripts.is_empty() {
            let ids: Vec<(String, String)> = doc
                .elements()
                .into_iter()
                .filter_map(|id| {
                    let element = doc.element(id)?;
                    let element_id = element.attr("id")?;
                    Some((element_id.to_string(), doc.text_content(id)))
                })
                .collect();
            let initial_title = doc.title().unwrap_or_default();
            let body_children: Vec<NodeId> = doc
                .find_first("body")
                .map(|body| {
                    doc.nodes[body]
                        .children
                        .iter()
                        .copied()
                        .filter(|child| doc.element(*child).is_some())
                        .collect()
                })
                .unwrap_or_default();
            let elements: Vec<js::JsElement> = doc
                .elements()
                .into_iter()
                .filter_map(|id| {
                    let element = doc.element(id)?;
                    Some(js::JsElement {
                        tag: element.tag.clone(),
                        id: element.attr("id").unwrap_or("").to_string(),
                        classes: element.attr("class").unwrap_or("").to_string(),
                        lang: element.attr("lang").unwrap_or("").to_string(),
                        is_body_child: body_children.contains(&id),
                    })
                })
                .collect();
            let execution = js::execute(&base_url, &initial_title, &ids, &elements, &scripts);
            console.extend(execution.logs);
            js_title = execution.title;
            js_location = execution.location;
            if !execution.writes.trim().is_empty() {
                let injected = inject_before_body_end(&html, &execution.writes);
                doc = Document::parse(&injected, &base_url);
            }
        }

        let html = doc.outer_html(doc.root);
        let mut title = js_title.or_else(|| doc.title());
        if title.as_deref().map(|value| value.trim().is_empty()).unwrap_or(true) {
            title = Some(default_title(&base_url));
        }
        let title = title.unwrap_or_else(|| "New Tab".to_string());

        let tree = layout_document(&doc, &stylesheet, self.config.width, &self.fonts)?;
        let painted = paint_tree(
            &tree,
            &self.fonts,
            self.config.min_height,
            self.config.max_height,
        );

        // Only a deliberate script navigation changes the tab URL. A `<base>`
        // element changes link resolution, not the page's own URL.
        let redirect_url = if js_redirects_left > 0 {
            js_location
                .filter(|location| location != &base_url && location != url)
                .and_then(|location| resolve_href(&base_url, &location))
        } else {
            None
        };
        let final_url = redirect_url.unwrap_or_else(|| url.to_string());

        Ok(Page {
            url: final_url.clone(),
            final_url,
            title,
            status,
            html,
            text: tree.visible_text(),
            console,
            links: painted.links,
            width: painted.width,
            height: painted.height,
            pixels: painted.pixels,
        })
    }

    fn collect_styles(&self, doc: &Document, base_url: &str) -> Stylesheet {
        let mut sheet = Stylesheet::default();
        for id in doc.elements() {
            let Some(element) = doc.element(id) else {
                continue;
            };
            match element.tag.as_str() {
                "style" => {
                    sheet.extend(&doc.text_content(id));
                }
                "link" => {
                    let rel = element.attr("rel").unwrap_or("").to_ascii_lowercase();
                    let Some(href) = element.attr("href") else {
                        continue;
                    };
                    if !rel.split_whitespace().any(|part| part == "stylesheet") {
                        continue;
                    }
                    if let Some(css_url) = resolve_href(base_url, href) {
                        if let Some(css) = self.fetch_subresource(&css_url, 2 * 1024 * 1024) {
                            sheet.extend(&css);
                        }
                    }
                }
                _ => {}
            }
        }
        sheet
    }

    fn collect_scripts(&self, doc: &Document, base_url: &str) -> Vec<String> {
        let mut scripts = Vec::new();
        for id in doc.find_by_tag("script") {
            let Some(element) = doc.element(id) else {
                continue;
            };
            if let Some(kind) = element.attr("type") {
                let kind = kind.to_ascii_lowercase();
                if !kind.is_empty() && !kind.contains("javascript") && kind != "module" && kind != "ecmascript" {
                    continue;
                }
            }
            if let Some(src) = element.attr("src") {
                if let Some(script_url) = resolve_href(base_url, src) {
                    if let Some(source) = self.fetch_subresource(&script_url, 1024 * 1024) {
                        scripts.push(source);
                    }
                }
            } else {
                let source = doc.text_content(id);
                if !source.trim().is_empty() {
                    scripts.push(source);
                }
            }
        }
        scripts
    }
}

struct Fetched {
    final_url: String,
    status: u16,
    body: String,
    content_type: String,
}

fn describe_reqwest_error(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "The connection timed out.".to_string()
    } else if error.is_connect() {
        format!("Could not connect to the server. {error}")
    } else {
        error.to_string()
    }
}

fn effective_base_url(doc: &Document, page_url: &str) -> String {
    if page_url.starts_with("ferrum://") {
        return page_url.to_string();
    }
    let Some(base) = doc.find_first("base") else {
        return page_url.to_string();
    };
    let Some(href) = doc.attr(base, "href") else {
        return page_url.to_string();
    };
    resolve_href(page_url, href).unwrap_or_else(|| page_url.to_string())
}

fn default_title(url: &str) -> String {
    if url.starts_with("ferrum://") {
        return "New Tab".to_string();
    }
    Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(|host| host.to_string()))
        .unwrap_or_else(|| url.to_string())
}

fn input_to_file_url(input: &str) -> Option<String> {
    let path = std::path::Path::new(input);
    if path.exists() {
        let absolute = std::fs::canonicalize(path).ok()?;
        return Url::from_file_path(absolute).ok().map(|url| url.to_string());
    }
    None
}

fn inject_before_body_end(html: &str, addition: &str) -> String {
    let lower = html.to_ascii_lowercase();
    if let Some(index) = lower.rfind("</body>") {
        let mut output = String::with_capacity(html.len() + addition.len());
        output.push_str(&html[..index]);
        output.push_str(addition);
        output.push_str(&html[index..]);
        output
    } else {
        format!("{html}{addition}")
    }
}

fn new_tab_html() -> String {
    r#"<!doctype html>
<html><head><meta charset="utf-8"><title>New Tab</title><style>
html, body { margin: 0; padding: 0; background: #f4f7fb; color: #17212b; font-family: sans-serif; }
.hero { max-width: 820px; margin: 0 auto; padding: 96px 28px 40px; text-align: center; }
.logo { display: inline-block; width: 64px; height: 64px; line-height: 64px; border-radius: 18px; background: #1a73e8; color: white; font-size: 34px; font-weight: bold; }
h1 { font-size: 46px; margin: 22px 0 8px; letter-spacing: -1.5px; }
.sub { color: #586577; font-size: 18px; margin: 0 0 36px; }
.panel { text-align: left; background: white; border: 1px solid #dfe6ef; border-radius: 16px; padding: 26px 28px; margin-top: 24px; }
.panel h2 { font-size: 20px; margin: 0 0 12px; }
.panel p, .panel li { color: #4c5a6b; font-size: 15px; line-height: 1.6; }
.tiles { margin-top: 22px; }
.tile { display: inline-block; width: 170px; margin: 6px; padding: 16px; background: white; border: 1px solid #dfe6ef; border-radius: 12px; vertical-align: top; }
.tile b { display: block; color: #1a73e8; margin-bottom: 5px; }
.tile span { color: #5c6a7a; font-size: 13px; }
.foot { margin-top: 28px; color: #8190a2; font-size: 13px; }
code { font-family: monospace; background: #eef2f7; padding: 2px 5px; border-radius: 4px; font-size: 13px; }
a { color: #1a73e8; }
</style></head><body>
<div class="hero">
  <div class="logo">F</div>
  <h1>Ferrum</h1>
  <p class="sub">A browser engine written from scratch in Rust.</p>
  <div class="panel">
    <h2>Start browsing</h2>
    <p>Type a web address or a search query in the address bar and press Enter. Ferrum fetches the page, builds a DOM, applies CSS, runs inline JavaScript with Boa, then lays out and paints the result in pure Rust.</p>
    <div class="tiles">
      <div class="tile"><b><a href="https://example.com">example.com</a></b><span>A minimal first page</span></div>
      <div class="tile"><b><a href="https://www.rust-lang.org">rust-lang.org</a></b><span>Rust language site</span></div>
      <div class="tile"><b><a href="https://en.wikipedia.org/wiki/Web_browser">Wikipedia</a></b><span>Article about browsers</span></div>
      <div class="tile"><b><a href="https://html.duckduckgo.com/html/?q=Rust+browser+engine">Search</a></b><span>DuckDuckGo HTML</span></div>
    </div>
  </div>
  <p class="foot">Ferrum 0.1 &middot; one engine, every pixel painted in Rust</p>
</div>
</body></html>"#
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_addresses_and_queries() {
        let engine = Engine::new(EngineConfig {
            font_dir: Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")),
            enable_js: false,
            ..EngineConfig::default()
        })
        .unwrap();
        assert_eq!(engine.normalize_input("example.com"), "https://example.com/");
        assert_eq!(engine.normalize_input("localhost:3000/x"), "http://localhost:3000/x");
        assert_eq!(engine.normalize_input("ferrum://newtab"), "ferrum://newtab");
        assert!(engine.normalize_input("rust browser").starts_with("https://html.duckduckgo.com/html/?q="));
    }

    #[test]
    fn renders_inline_html_offline() {
        let engine = Engine::new(EngineConfig {
            width: 800,
            min_height: 320,
            max_height: 4000,
            font_dir: Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")),
            ..EngineConfig::default()
        })
        .unwrap();
        let page = engine.render_html(
            "ferrum://offline",
            "<!doctype html><html><head><title>Offline</title><style>body{background:#fff}h1{color:#134e9c}</style></head><body><h1>Hello</h1><p>Body text</p><script>document.title='JS Title'; console.log('ok');</script></body></html>",
            200,
        );
        assert_eq!(page.title, "JS Title");
        assert!(page.console.contains(&"ok".to_string()));
        assert!(page.text.contains("Hello"));
        assert_eq!(page.width, 800);
    }
}
