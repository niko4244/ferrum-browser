//! Ferrum's four-role agent swarm.
//!
//! `ferrum-swarm brief` is deterministic and offline: it prints the role chart
//! used to plan and review the browser. `ferrum-swarm run --task "..."` sends
//! one task to four Swarms agents concurrently through OpenRouter.

use std::env;
use std::time::Duration;
use swarms_rs::llm::provider::openrouter::OpenRouter;
use swarms_rs::structs::agent::Agent;
use swarms_rs::structs::concurrent_workflow::ConcurrentWorkflow;
use swarms_rs::structs::conversation::{Content, Message, Role};

const DEFAULT_MODEL: &str = "openrouter/auto";
const WORKFLOW_NAME: &str = "FerrumBrowserSwarm";
/// A round runs every role that has not answered yet. Extra rounds retry the
/// roles that failed, for example after a free-model rate limit (HTTP 429).
const MAX_ROUNDS: usize = 3;
/// Wait before extra round 2 and 3; free-model limits usually reset in a minute.
const ROUND_DELAYS_MS: [u64; 2] = [6_000, 20_000];
/// A round with no reply after this many seconds is cancelled and retried.
/// The HTTP client has no timeout of its own, so one stalled request could
/// otherwise hold the whole run open forever.
const ROUND_TIMEOUT_SECS: u64 = 150;

/// One specialist in the swarm. The same definition drives the offline brief
/// and the live Swarms agent, so the two views cannot drift apart.
pub struct SwarmRole {
    pub name: &'static str,
    pub focus: &'static str,
    pub deliverables: &'static [&'static str],
    pub system_prompt: &'static str,
}

pub const ROLES: [SwarmRole; 4] = [
    SwarmRole {
        name: "Architect",
        focus: "Navigation, tabs and security boundaries",
        deliverables: &[
            "Define tab/session state transitions for new tab, navigate, back, forward, reload and close.",
            "Draw the trust boundary between network input, DOM, JavaScript and the renderer; list what must never cross it.",
            "Specify URL normalization and scheme policy, including which schemes the browser may open.",
        ],
        system_prompt: "You are the Architect for Ferrum, a from-scratch browser written in Rust. Review navigation, tab and session state, URL and scheme handling, and security boundaries between untrusted web content, the DOM, JavaScript and the desktop shell. Give concrete, incremental changes that fit an early-stage engine. Call out unsafe defaults and missing isolation. Be specific and concise; prefer numbered actions over general advice.",
    },
    SwarmRole {
        name: "Engine Scout",
        focus: "HTML, CSS, layout, JavaScript and paint gaps",
        deliverables: &[
            "Audit the fetch -> DOM -> CSS cascade -> layout -> paint -> page pipeline for missing behavior and ordering bugs.",
            "Name the highest-impact rendering gaps (for example inline formatting, images, tables or flexbox) and a small test that proves each fix.",
            "Identify JavaScript bridge limits and crash, hang or redirect-loop risks, with a safe fallback for each.",
        ],
        system_prompt: "You are the Engine Scout for Ferrum, a Rust browser engine. Inspect how HTML parsing (html5ever/scraper), the CSS cascade, block/inline layout with fontdue text measurement, the software rasterizer and inline JavaScript through Boa fit together. Find correctness gaps, likely panics, ordering bugs and missing tests in that pipeline. Recommend small, testable improvements in priority order. Do not propose replacing the engine with a system webview.",
    },
    SwarmRole {
        name: "UI Scout",
        focus: "Desktop chrome, accessibility and user experience",
        deliverables: &[
            "Review tab strip, navigation controls, address bar, link click mapping and scrolling for everyday browser ergonomics.",
            "List keyboard shortcuts and focus behavior a desktop browser must provide, including how to expose them in the UI.",
            "Flag accessibility gaps (contrast, text sizing, focus visibility, screen-reader labels) and error/empty/loading states that need design.",
        ],
        system_prompt: "You are the UI Scout for Ferrum, a desktop browser built with egui/eframe on top of a software-rendered page image. Review the browser chrome, tabs, address bar, navigation controls, link hit testing, scrolling and feedback states. Prioritize keyboard access, focus visibility, readable defaults and honest status for slow loads and errors. Give concrete UI changes and acceptance checks; keep scope realistic for a prototype.",
    },
    SwarmRole {
        name: "Test Critic",
        focus: "Risks, missing tests and failure modes",
        deliverables: &[
            "Build a risk list for crashes, unbounded memory or CPU use, network failures, hostile HTML/CSS/JavaScript and broken history state.",
            "Map each top risk to a focused test at unit, integration or manual-GUI level and note which checks can run headless.",
            "Propose release gates and a short manual smoke script for the desktop browser, including what must be verified by a person.",
        ],
        system_prompt: "You are the Test Critic for Ferrum, an early Rust browser. Attack the design: find crash paths, resource exhaustion, malicious or broken page input, incorrect navigation/history state, build failures and untested claims. For each important risk, give a concrete test or check and say whether it runs headless or needs a human in front of the GUI. End with a short prioritized release gate. Do not invent evidence or claim tests exist when they do not.",
    },
];

/// Render the offline role chart. Output is deterministic and has no network or
/// API-key dependency.
pub fn render_brief() -> String {
    let mut output = String::new();
    output.push_str("FERRUM SWARM BRIEF\n");
    output.push_str("Browser engine and desktop shell written in Rust.\n");
    output.push_str("Roles: 4 (concurrent review; no shared write access)\n\n");
    for (index, role) in ROLES.iter().enumerate() {
        output.push_str(&format!("{}. {} - {}\n", index + 1, role.name, role.focus));
        for deliverable in role.deliverables {
            output.push_str(&format!("   - {deliverable}\n"));
        }
        output.push('\n');
    }
    output.push_str("Modes:\n");
    output.push_str("  ferrum-swarm brief                      Print this brief offline.\n");
    output.push_str("  ferrum-swarm run --task \"<question>\"    Run all four roles through Swarms and OpenRouter.\n");
    output.push_str(&format!(
        "  Live mode reads OPENROUTER_API_KEY and FERRUM_SWARM_MODEL (default: {DEFAULT_MODEL}).\n"
    ));
    output
}

fn usage() -> &'static str {
    "Usage:\n  ferrum-swarm brief\n  ferrum-swarm run --task \"<task>\"\n  ferrum-swarm run \"<task>\"\n"
}

/// Extract the task text from the arguments after `run`.
fn parse_task(args: &[String]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut index = 0usize;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--task" {
            if index + 1 < args.len() {
                parts.push(args[index + 1].clone());
            }
            index += 2;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--task=") {
            parts.push(value.to_string());
            index += 1;
            continue;
        }
        parts.push(arg.clone());
        index += 1;
    }
    let task = parts.join(" ").trim().to_string();
    (!task.is_empty()).then_some(task)
}

fn content_text(content: &Content) -> &str {
    match content {
        Content::Text(text) => text,
        other => {
            // `Content` does not expose a borrowed string for tool calls. This
            // branch is never hit by the review agents (they have no tools),
            // but the live path handles it through Display in `message_body`.
            let _ = other;
            ""
        }
    }
}

fn message_body(content: &Content) -> String {
    let text = content_text(content);
    let text = if text.is_empty() {
        content.to_string()
    } else {
        text.to_string()
    };
    strip_timestamp(&text).to_string()
}

/// Swarms' short memory prefixes each stored message with a timestamp line.
fn strip_timestamp(text: &str) -> &str {
    if let Some(rest) = text.strip_prefix("Timestamp(millis): ") {
        if let Some((_, body)) = rest.split_once('\n') {
            return body.trim_start();
        }
    }
    text.trim()
}

fn role_name(role: &Role) -> &str {
    match role {
        Role::User(name) | Role::Assistant(name) => name.as_str(),
    }
}

fn role_rank(role: &Role) -> usize {
    let name = role_name(role);
    ROLES
        .iter()
        .position(|candidate| candidate.name == name)
        .unwrap_or(ROLES.len())
}

/// True when `history` holds an assistant message from this role.
fn role_answered(history: &[Message], role: &SwarmRole) -> bool {
    history
        .iter()
        .any(|message| matches!(&message.role, Role::Assistant(name) if name == role.name))
}

/// Print agent messages in role order and return a compact summary.
fn format_run_output(model: &str, task: &str, history: &[Message]) -> String {
    let mut assistant: Vec<(&Role, String)> = history
        .iter()
        .filter(|message| matches!(message.role, Role::Assistant(_)))
        .map(|message| (&message.role, message_body(&message.content)))
        .collect();
    assistant.sort_by_key(|(role, _)| role_rank(role));

    let mut output = String::new();
    output.push_str(&format!("Ferrum swarm | model: {model}\n"));
    output.push_str(&format!("Task: {task}\n\n"));
    for (role, body) in &assistant {
        output.push_str(&format!("--- {} ---\n{}\n\n", role_name(role), body.trim()));
    }
    if assistant.is_empty() {
        output.push_str("(No agent returned a response.)\n\n");
    }
    let name_list = if assistant.is_empty() {
        "none".to_string()
    } else {
        assistant
            .iter()
            .map(|(role, _)| role_name(role))
            .collect::<Vec<_>>()
            .join(", ")
    };
    output.push_str(&format!(
        "SUMMARY: {}/{} roles answered ({name_list}). Concurrent fan-out; treat findings as advice for the maintainer to verify, not as merged changes.\n",
        assistant.len(),
        ROLES.len()
    ));
    let missing: Vec<&str> = ROLES
        .iter()
        .filter(|role| !role_answered(history, role))
        .map(|role| role.name)
        .collect();
    if !missing.is_empty() {
        output.push_str(&format!("NO ANSWER: {}\n", missing.join(", ")));
    }
    output
}

fn configured_model() -> String {
    env::var("FERRUM_SWARM_MODEL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_MODEL.to_string())
}

/// Build one review agent. The task-evaluator tool is disabled: with it on,
/// a model can spend its only loop on a `task_evaluator` call marked
/// "Incomplete" and return no review text at all.
fn build_agent(client: &OpenRouter, role: &SwarmRole) -> Box<dyn Agent> {
    Box::new(
        client
            .agent_builder()
            .agent_name(role.name)
            .system_prompt(role.system_prompt)
            .max_loops(1)
            .disable_task_complete_tool()
            .build(),
    )
}

async fn run_live(task: String) -> Result<(), String> {
    let model = configured_model();
    // OpenRouter::from_env() panics when the key is missing, so never construct
    // the client until we have verified a non-empty key.
    let client = OpenRouter::from_env_with_model(model.as_str());
    let mut answered: Vec<Message> = Vec::new();
    let mut last_errors: Vec<String> = Vec::new();
    // The concurrent workflow drops a role that fails, so run it in rounds:
    // each extra round fans out only to the roles still without an answer.
    for round in 0..MAX_ROUNDS {
        let pending: Vec<&SwarmRole> = ROLES
            .iter()
            .filter(|role| !role_answered(&answered, role))
            .collect();
        if pending.is_empty() {
            break;
        }
        if round > 0 {
            let delay = ROUND_DELAYS_MS[(round - 1).min(ROUND_DELAYS_MS.len() - 1)];
            eprintln!(
                "ferrum-swarm: round {}: retry {} role(s) after {} s",
                round + 1,
                pending.len(),
                delay / 1000
            );
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let agents: Vec<Box<dyn Agent>> = pending
            .iter()
            .map(|role| build_agent(&client, role))
            .collect();
        let workflow = ConcurrentWorkflow::builder()
            .name(WORKFLOW_NAME)
            .description("Four specialist reviews of the Ferrum Rust browser, run concurrently.")
            .agents(agents)
            .build();
        match tokio::time::timeout(
            Duration::from_secs(ROUND_TIMEOUT_SECS),
            workflow.run(task.clone()),
        )
        .await
        {
            Ok(Ok(result)) => {
                last_errors.clear();
                answered.extend(
                    result
                        .history
                        .into_iter()
                        .filter(|message| matches!(message.role, Role::Assistant(_))),
                );
            }
            Ok(Err(error)) => {
                let text = format!("round {}: {error}", round + 1);
                eprintln!("ferrum-swarm: {text}");
                last_errors.push(text);
            }
            Err(_) => {
                let text = format!(
                    "round {}: no reply within {} s",
                    round + 1,
                    ROUND_TIMEOUT_SECS
                );
                eprintln!("ferrum-swarm: {text}");
                last_errors.push(text);
            }
        }
    }
    print!("{}", format_run_output(&model, &task, &answered));
    for error in &last_errors {
        eprintln!("ferrum-swarm: {error}");
    }
    Ok(())
}

/// Returns the process exit code: 0 success, 1 live-run failure, 2 usage or
/// missing configuration.
async fn real_main() -> i32 {
    let args: Vec<String> = env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("brief");
    match command {
        "brief" | "--brief" => {
            print!("{}", render_brief());
            0
        }
        "help" | "--help" | "-h" => {
            print!("{}", usage());
            0
        }
        "run" => {
            let Some(task) = parse_task(&args[1..]) else {
                eprintln!("ferrum-swarm: `run` needs a task.\n{}", usage());
                return 2;
            };
            let has_key = env::var("OPENROUTER_API_KEY")
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false);
            if !has_key {
                eprintln!(
                    "ferrum-swarm: OPENROUTER_API_KEY is not set. Export an OpenRouter key to run the live swarm, or use `ferrum-swarm brief` offline."
                );
                return 2;
            }
            match run_live(task).await {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("ferrum-swarm: {error}");
                    1
                }
            }
        }
        other => {
            eprintln!("ferrum-swarm: unknown command `{other}`.\n{}", usage());
            2
        }
    }
}

#[tokio::main]
async fn main() {
    let code = real_main().await;
    if code != 0 {
        std::process::exit(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_lists_all_four_roles_and_deliverables() {
        let brief = render_brief();
        for role in &ROLES {
            assert!(brief.contains(role.name), "missing role {}", role.name);
            assert!(
                brief.contains(role.focus),
                "missing focus for {}",
                role.name
            );
            assert!(!role.deliverables.is_empty());
            for deliverable in role.deliverables {
                assert!(
                    brief.contains(deliverable),
                    "missing deliverable for {}: {deliverable}",
                    role.name
                );
            }
            assert!(!role.system_prompt.trim().is_empty());
        }
        assert_eq!(ROLES.len(), 4);
    }

    #[test]
    fn brief_is_deterministic_and_offline() {
        let first = render_brief();
        let second = render_brief();
        assert_eq!(first, second);
        assert!(first.starts_with("FERRUM SWARM BRIEF\n"));
        assert!(first.contains("OFFLINE") || first.contains("offline"));
        // The brief must not need an API key to render.
        assert!(first.contains("OPENROUTER_API_KEY"));
    }

    #[test]
    fn parses_task_forms_and_role_order() {
        let expected = Some("review tabs".to_string());
        assert_eq!(parse_task(&["--task".into(), "review tabs".into()]), expected);
        assert_eq!(parse_task(&["--task=review tabs".into()]), expected);
        assert_eq!(parse_task(&["review".into(), "tabs".into()]), expected);
        assert_eq!(parse_task(&["--task".into()]), None);

        let history = vec![
            swarms_rs::structs::conversation::Message {
                role: Role::User("User".into()),
                content: Content::Text("task".into()),
            },
            swarms_rs::structs::conversation::Message {
                role: Role::Assistant("Test Critic".into()),
                content: Content::Text("Timestamp(millis): 1 \nCritic body".into()),
            },
            swarms_rs::structs::conversation::Message {
                role: Role::Assistant("Architect".into()),
                content: Content::Text("Timestamp(millis): 2 \nArchitect body".into()),
            },
        ];
        let output = format_run_output("openrouter/auto", "task", &history);
        let architect = output.find("--- Architect ---").unwrap();
        let critic = output.find("--- Test Critic ---").unwrap();
        assert!(architect < critic, "roles should print in brief order");
        assert!(output.contains("Architect body"));
        assert!(!output.contains("Timestamp(millis)"));
        assert!(output.contains("SUMMARY: 2/4 roles answered"));
    }
}
