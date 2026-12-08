//! `hearth` CLI: skill scanner diagnostics, stdio MCP tool inspector, and interactive agent runner.

use async_trait::async_trait;
use clap::{Parser, Subcommand};
use hearth_core::{AgentSession, SessionConfig};
use hearth_proto::{ApprovalRequest, RiskLevel, SessionEvent, UserQuestionRequest};
use hearth_runtime::{
    default_skill_roots, scan_skill_roots, HostCallbacks, McpStdioClient, RuntimeDriver, ToolRouter,
};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
#[command(name = "hearth", about = "Hearth cross-platform embedded agent CLI")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Scan universal skill directories and verify `.skill-lock.json` hashes.
    Skills {
        /// Optional workspace directory (defaults to current working directory).
        #[arg(long)]
        cwd: Option<PathBuf>,
        /// Optional app config directory for imported skills.
        #[arg(long)]
        config_dir: Option<PathBuf>,
    },
    /// Connect to a stdio MCP server via `rmcp` and print its discovered tools.
    McpList {
        /// MCP server executable (e.g. `npx`, `uvx`, or local binary).
        program: String,
        /// Arguments passed to the MCP server process.
        #[arg(trailing_var_arg = true)]
        args: Vec<String>,
    },
    /// Run one agent turn against a configured provider preset or custom OpenAI-compatible endpoint.
    Chat {
        /// Prompt text to send to the agent.
        prompt: String,
        /// Built-in provider preset id or alias (e.g. `openai`, `claude`, `gemini`, `deepseek`, `ollama`).
        #[arg(long, env = "HEARTH_PRESET")]
        preset: Option<String>,
        #[arg(long, env = "HEARTH_BASE_URL")]
        base_url: Option<String>,
        #[arg(long, env = "OPENAI_API_KEY", default_value = "")]
        api_key: String,
        #[arg(long, env = "HEARTH_MODEL")]
        model: Option<String>,
        #[arg(long, default_value = "You are Hearth, a helpful local-first assistant.")]
        system_prompt: String,
        /// Extra HTTP header in `Key:Value` form (repeatable, e.g. `--header x-opencode-session:ses_1`).
        #[arg(long = "header")]
        headers: Vec<String>,
        /// Optional stdio MCP server command (`program arg1 arg2 ...`) to attach.
        #[arg(long)]
        mcp_cmd: Option<String>,
        /// Load skills from universal roots (`<cwd>/.agents/skills`, `~/.agents/skills`, etc.).
        #[arg(long, default_value_t = false)]
        load_skills: bool,
    },
}

struct TerminalCallbacks;

#[async_trait]
impl HostCallbacks for TerminalCallbacks {
    fn on_event(&self, event: &SessionEvent) {
        match event {
            SessionEvent::AssistantDelta { delta, .. } => {
                print!("{delta}");
                let _ = io::stdout().flush();
            }
            SessionEvent::ToolCallScheduled { name, .. } => {
                eprintln!("\n[tool] scheduled: {name}");
            }
            SessionEvent::ToolCallCompleted {
                call_id, is_error, ..
            } => {
                eprintln!("[tool] completed: {call_id} (is_error={is_error})");
            }
            SessionEvent::Error { error } => {
                eprintln!("\n[error] {}: {}", error.code_str(), error.message);
            }
            _ => {}
        }
    }

    async fn on_approval(&self, req: &ApprovalRequest) -> (bool, Option<String>) {
        let risk = req.risk;
        let name = req.name.clone();
        let summary = req.summary.clone();
        let line = tokio::task::spawn_blocking(move || {
            eprint!("\n[approval:{risk:?}] Allow `{name}`? ({summary}) [y/N]: ");
            let _ = io::stderr().flush();
            let mut buf = String::new();
            let _ = io::stdin().lock().read_line(&mut buf);
            buf
        })
        .await
        .unwrap_or_default();
        let approved = matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes");
        if approved {
            (true, None)
        } else {
            (false, Some("denied in terminal".to_string()))
        }
    }

    async fn on_user_question(&self, q: &UserQuestionRequest) -> String {
        let id = q.id.clone();
        let prompt = q.prompt.clone();
        let options = q.options.clone();
        tokio::task::spawn_blocking(move || {
            eprintln!("\n[ask_user:{id}] {prompt}");
            if !options.is_empty() {
                eprintln!("Options: {}", options.join(" | "));
            }
            eprint!("Answer: ");
            let _ = io::stderr().flush();
            let mut buf = String::new();
            let _ = io::stdin().lock().read_line(&mut buf);
            buf.trim().to_string()
        })
        .await
        .unwrap_or_default()
    }
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    match cli.command {
        Commands::Skills { cwd, config_dir } => {
            let effective_cwd = cwd.or_else(|| std::env::current_dir().ok());
            let roots = default_skill_roots(effective_cwd.as_deref(), config_dir.as_deref());
            let report = scan_skill_roots(&roots);
            println!("Discovered {} skill(s):", report.skills.len());
            for s in &report.skills {
                println!(
                    "  - {} ({}) [{}]",
                    s.meta.name,
                    s.meta.description,
                    s.file_path.display()
                );
            }
            if !report.skipped.is_empty() {
                println!("Skipped {} entry/entries:", report.skipped.len());
                for r in &report.skipped {
                    println!("  ! {r}");
                }
            }
        }
        Commands::McpList { program, args } => {
            match McpStdioClient::spawn(&program, &program, &args).await {
                Ok(client) => {
                    match client.list_tool_specs(RiskLevel::Write).await {
                        Ok(specs) => {
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&specs).unwrap_or_default()
                            );
                        }
                        Err(e) => {
                            eprintln!("error: {e}");
                            std::process::exit(1);
                        }
                    }
                    client.shutdown().await;
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
            }
        }
        Commands::Chat {
            prompt,
            preset,
            base_url,
            api_key,
            model,
            system_prompt,
            headers,
            mcp_cmd,
            load_skills,
        } => {
            let mut router = ToolRouter::new();
            let mut mcp_clients = Vec::new();
            if let Some(cmd_line) = mcp_cmd {
                let parts: Vec<String> = cmd_line.split_whitespace().map(String::from).collect();
                if let Some((program, args)) = parts.split_first() {
                    match McpStdioClient::spawn(program, program, args).await {
                        Ok(client) => {
                            let client = Arc::new(client);
                            if let Err(e) = router
                                .register_mcp_client(client.clone(), RiskLevel::Write)
                                .await
                            {
                                eprintln!("failed to list MCP tools: {e}");
                                std::process::exit(1);
                            }
                            mcp_clients.push(client);
                        }
                        Err(e) => {
                            eprintln!("failed to spawn MCP server: {e}");
                            std::process::exit(1);
                        }
                    }
                }
            }

            let mut cfg = if let Some(preset_id) = preset {
                let resolved_key = if api_key.is_empty() {
                    hearth_core::find_preset(&preset_id)
                        .and_then(|p| std::env::var(&p.api_key_env).ok())
                        .unwrap_or_default()
                } else {
                    api_key
                };
                match hearth_core::session_config_from_preset(
                    &preset_id,
                    resolved_key,
                    model,
                    base_url,
                    system_prompt,
                ) {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("invalid preset `{preset_id}`: {}", e.message);
                        std::process::exit(1);
                    }
                }
            } else {
                SessionConfig {
                    provider: hearth_core::ProviderKind::OpenAiCompatible,
                    base_url: base_url.unwrap_or_else(|| "https://api.openai.com/v1".to_string()),
                    api_key,
                    model: model.unwrap_or_else(|| "gpt-4o-mini".to_string()),
                    system_prompt,
                    max_turns: 12,
                    max_total_tokens: 200_000,
                    max_output_tokens: 8_192,
                    context_window: 128_000,
                    compaction_threshold_percent: 80,
                    compaction_keep_recent_turns: 2,
                    max_compactions_per_turn: 2,
                    mode: hearth_proto::SessionMode::Normal,
                    max_tool_output_bytes: 32 * 1024,
                    enable_prompt_caching: false,
                    temperature: None,
                    top_p: None,
                    reasoning_effort: None,
                    thinking_budget_tokens: None,
                    response_format: None,
                    fallback_profiles: Vec::new(),
                    permission_rules: Vec::new(),
                    max_cost_usd: None,
                    extra_headers: Vec::new(),
                    tools: Vec::new(),
                }
            };
            for raw in headers {
                if let Some((k, v)) = raw.split_once(':') {
                    cfg.extra_headers
                        .push((k.trim().to_string(), v.trim().to_string()));
                }
            }
            cfg.tools = router.tool_specs();
            let mut session = AgentSession::new(cfg);

            if load_skills {
                let cwd = std::env::current_dir().ok();
                let roots = default_skill_roots(cwd.as_deref(), None);
                let report = scan_skill_roots(&roots);
                let loaded = report.load_into_session(&mut session);
                eprintln!("[skills] loaded {loaded} skill(s)");
            }

            let driver = RuntimeDriver::new();
            let cb = TerminalCallbacks;
            match driver.run_turn(&mut session, prompt, &router, &cb).await {
                Ok((_, usage)) => {
                    println!(
                        "\n[done] tokens: prompt={}, completion={}, total={}",
                        usage.prompt_tokens, usage.completion_tokens, usage.total_tokens
                    );
                }
                Err(err) => {
                    eprintln!("\n[failed] {}: {}", err.code_str(), err.message);
                    std::process::exit(1);
                }
            }

            drop(router);
            for client in mcp_clients {
                if let Ok(owned) = Arc::try_unwrap(client) {
                    owned.shutdown().await;
                }
            }
        }
    }
}
