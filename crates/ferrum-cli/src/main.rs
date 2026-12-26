//! Heads-down Ferrum: fetch, render and export a page without a display.

use ferrum_core::{Engine, EngineConfig};
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

const HELP: &str = r#"Ferrum CLI - a headless browser written in Rust

USAGE:
    ferrum-cli browse <url-or-query> [OPTIONS]
    ferrum-cli --help | --version

OPTIONS:
    -o, --out <FILE>        Save the rendered page as a PNG
        --dump-text         Print the readable page text
        --dump-dom          Print the serialized DOM
        --dump-links        Print one clickable link URL per line
        --dump-console      Print JavaScript console output
        --json              Print a JSON summary (use alone or with --out)
        --width <PX>        Viewport width in CSS pixels (default 1280)
        --min-height <PX>   Minimum image height (default 640)
        --max-height <PX>   Maximum full-page image height (default 12000)
        --no-js             Disable inline and external JavaScript
        --timeout <SECS>    Network timeout in seconds (default 25)
        --user-agent <UA>   Override the HTTP User-Agent

EXAMPLES:
    ferrum-cli browse https://example.com --out screenshots/example.png
    ferrum-cli browse example.com --dump-text
    ferrum-cli browse ./fixtures/demo.html --out demo.png --json

The URL may be a full URL, a bare host such as example.com, a local path,
a file:// URL, ferrum://newtab, about:blank, or a search query.
"#;

#[derive(Debug, Default)]
struct Options {
    input: Option<String>,
    out: Option<PathBuf>,
    dump_text: bool,
    dump_dom: bool,
    dump_links: bool,
    dump_console: bool,
    json: bool,
    width: Option<u32>,
    min_height: Option<u32>,
    max_height: Option<u32>,
    no_js: bool,
    timeout_secs: Option<u64>,
    user_agent: Option<String>,
}

enum Parsed {
    Help,
    Version,
    Run(Options),
}

fn parse_args(args: &[String]) -> Result<Parsed, String> {
    if args.is_empty() || args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(Parsed::Help);
    }
    if args.len() == 1 && (args[0] == "--version" || args[0] == "-V") {
        return Ok(Parsed::Version);
    }
    let mut index = 0usize;
    if args[0] == "browse" {
        index = 1;
    } else if args[0].starts_with('-') && args[0] != "--" {
        return Err(format!("unknown option '{}'", args[0]));
    }
    let mut options = Options::default();
    while index < args.len() {
        let arg = &args[index];
        let mut take_value = |name: &str| -> Result<String, String> {
            index += 1;
            args.get(index)
                .cloned()
                .ok_or_else(|| format!("option {name} needs a value"))
        };
        match arg.as_str() {
            "-o" | "--out" => options.out = Some(PathBuf::from(take_value("--out")?)),
            "--dump-text" => options.dump_text = true,
            "--dump-dom" => options.dump_dom = true,
            "--dump-links" => options.dump_links = true,
            "--dump-console" => options.dump_console = true,
            "--json" => options.json = true,
            "--no-js" => options.no_js = true,
            "--width" => {
                let value = take_value("--width")?;
                options.width = Some(parse_u32("--width", &value)?);
            }
            "--min-height" => {
                let value = take_value("--min-height")?;
                options.min_height = Some(parse_u32("--min-height", &value)?);
            }
            "--max-height" => {
                let value = take_value("--max-height")?;
                options.max_height = Some(parse_u32("--max-height", &value)?);
            }
            "--timeout" => {
                let value = take_value("--timeout")?;
                options.timeout_secs = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| format!("invalid --timeout value '{value}'"))?,
                );
            }
            "--user-agent" => options.user_agent = Some(take_value("--user-agent")?),
            "--" => {
                index += 1;
                if let Some(rest) = args.get(index) {
                    set_input(&mut options, rest)?;
                }
                index += 1;
                continue;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option '{other}' (try --help)"));
            }
            other => set_input(&mut options, other)?,
        }
        index += 1;
    }
    if options.input.is_none() {
        return Err("missing URL or search query (try --help)".to_string());
    }
    Ok(Parsed::Run(options))
}

fn set_input(options: &mut Options, value: &str) -> Result<(), String> {
    if options.input.replace(value.to_string()).is_some() {
        return Err(format!("unexpected extra argument '{value}'"));
    }
    Ok(())
}

fn parse_u32(name: &str, value: &str) -> Result<u32, String> {
    let parsed = value
        .parse::<u32>()
        .map_err(|_| format!("invalid {name} value '{value}'"))?;
    if parsed == 0 {
        return Err(format!("{name} must be greater than zero"));
    }
    Ok(parsed)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match parse_args(&args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("ferrum-cli: {message}");
            std::process::exit(2);
        }
    };
    match parsed {
        Parsed::Help => {
            print!("{HELP}");
        }
        Parsed::Version => {
            println!("ferrum-cli {}", env!("CARGO_PKG_VERSION"));
        }
        Parsed::Run(options) => {
            if let Err(message) = run(options) {
                eprintln!("ferrum-cli: {message}");
                std::process::exit(1);
            }
        }
    }
}

fn run(options: Options) -> Result<(), String> {
    let mut config = EngineConfig::default();
    if let Some(width) = options.width {
        config.width = width.clamp(320, 3840);
    }
    if let Some(min_height) = options.min_height {
        config.min_height = min_height.clamp(1, 20_000);
    }
    if let Some(max_height) = options.max_height {
        config.max_height = max_height.clamp(config.min_height, 60_000);
    }
    if options.no_js {
        config.enable_js = false;
    }
    if let Some(seconds) = options.timeout_secs {
        config.timeout = Duration::from_secs(seconds.max(1));
    }
    if let Some(user_agent) = &options.user_agent {
        config.user_agent = user_agent.clone();
    }
    let engine = Engine::new(config).map_err(|error| format!("could not start engine: {error}"))?;
    let input = options.input.clone().unwrap_or_default();
    let page = engine.navigate(&input);

    let mut saved_path: Option<String> = None;
    if let Some(out) = &options.out {
        if let Some(parent) = out.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
            }
        }
        page.save_png(out)
            .map_err(|error| format!("cannot write {}: {error}", out.display()))?;
        saved_path = Some(out.display().to_string());
    }

    let has_dump = options.dump_text || options.dump_dom || options.dump_links || options.dump_console;
    if options.dump_text {
        println!("{}", page.text);
    }
    if options.dump_dom {
        println!("{}", page.html);
    }
    if options.dump_links {
        for link in &page.links {
            println!("{}", link.href);
        }
    }
    if options.dump_console {
        for line in &page.console {
            println!("{line}");
        }
    }
    if options.json {
        let summary = json!({
            "url": page.url,
            "final_url": page.final_url,
            "title": page.title,
            "status": page.status,
            "width": page.width,
            "height": page.height,
            "text_chars": page.text.chars().count(),
            "link_count": page.links.len(),
            "console": page.console,
            "out": saved_path,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&summary).map_err(|error| error.to_string())?
        );
    } else if !has_dump {
        let location = if page.final_url != input {
            format!(" -> {}", page.final_url)
        } else {
            String::new()
        };
        println!(
            "{}: {}{} [{}x{} px, status {}, {} links]{}",
            page.title,
            input,
            location,
            page.width,
            page.height,
            page.status,
            page.links.len(),
            saved_path
                .as_ref()
                .map(|path| format!(", saved to {path}"))
                .unwrap_or_default()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parses_browse_options_in_any_order() {
        let Parsed::Run(options) = parse_args(&args(&[
            "browse",
            "--out",
            "shot.png",
            "example.com",
            "--dump-text",
            "--width",
            "900",
            "--no-js",
        ]))
        .expect("valid args") else {
            panic!("expected run");
        };
        assert_eq!(options.input.as_deref(), Some("example.com"));
        assert_eq!(options.out, Some(PathBuf::from("shot.png")));
        assert!(options.dump_text);
        assert!(options.no_js);
        assert_eq!(options.width, Some(900));
    }

    #[test]
    fn rejects_missing_input_and_bad_width() {
        assert!(parse_args(&args(&["browse", "--dump-text"])).is_err());
        assert!(parse_args(&args(&["browse", "example.com", "--width", "zero"])).is_err());
        assert!(matches!(parse_args(&args(&["--help"])).unwrap(), Parsed::Help));
    }
}
