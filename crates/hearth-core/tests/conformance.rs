//! Deterministic byte-exact conformance replay gate (ported from `firefly-agent`).
//!
//! Zero network, zero `tokio`: five scripted baseline scenarios drive the pure
//! Sans-IO `AgentSession` and the produced event log must match
//! `tests/fixtures/baseline.events.json` BYTE FOR BYTE (canonical `serde_json`
//! serialization with sorted object keys).
//!
//! Deliberately regenerate the baseline only when changing event contracts:
//! `HEARTH_REGEN_BASELINE=1 cargo test -p hearth-core --test conformance`

use hearth_core::{AgentSession, SessionConfig};
use hearth_proto::{FinishReason, InboxKind, NextAction, RiskLevel, SessionEvent, ToolSpec};
use std::collections::VecDeque;

fn base_config() -> SessionConfig {
    SessionConfig {
        provider: hearth_core::ProviderKind::OpenAiCompatible,
        base_url: "https://api.example.invalid/v1".into(),
        api_key: "sk-test".into(),
        model: "fake-model".into(),
        system_prompt: "You are Hearth's agent.".into(),
        max_turns: 8,
        max_total_tokens: 100_000,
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
        tools: vec![
            ToolSpec {
                name: "echo".into(),
                description: "Echo a value back".into(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": { "value": { "type": "string" } },
                    "required": ["value"]
                }),
                risk: RiskLevel::ReadOnly,
            },
            ToolSpec {
                name: "steer_probe".into(),
                description: "Test tool that triggers a mid-flight steer".into(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": { "message": { "type": "string" } },
                    "required": ["message"]
                }),
                risk: RiskLevel::ReadOnly,
            },
        ],
    }
}

fn sse_text(chunks: &[&str], finish_reason: &str) -> String {
    let mut out = String::new();
    for c in chunks {
        let payload = serde_json::json!({
            "choices": [{ "delta": { "content": c } }]
        });
        out.push_str(&format!("data: {payload}\n\n"));
    }
    let end = serde_json::json!({
        "choices": [{ "delta": {}, "finish_reason": finish_reason }]
    });
    out.push_str(&format!("data: {end}\n\ndata: [DONE]\n\n"));
    out
}

fn sse_tool_calls(calls: &[(usize, &str, &str, &str)]) -> String {
    let mut out = String::new();
    for &(index, id, name, args) in calls {
        let payload = serde_json::json!({
            "choices": [{
                "delta": {
                    "tool_calls": [{
                        "index": index,
                        "id": id,
                        "type": "function",
                        "function": { "name": name, "arguments": args }
                    }]
                }
            }]
        });
        out.push_str(&format!("data: {payload}\n\n"));
    }
    out.push_str("data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n");
    out
}

fn run_scripted_scenario(prompt: &str, scripts: Vec<String>) -> Vec<SessionEvent> {
    let mut session = AgentSession::new(base_config());
    let mut queue = VecDeque::from(scripts);
    session.push_user_message(prompt.to_string());

    for _ in 0..32 {
        match session.step().action {
            NextAction::SendHttp { request } => {
                let sse = queue
                    .pop_front()
                    .expect("scripted SSE queue ran dry — scenario bug");
                session.feed_sse_bytes(&request.req_id, sse.as_bytes());
                session.finish_http(&request.req_id, 200, None);
            }
            NextAction::RunTools { calls } => {
                for call in calls {
                    if call.name == "steer_probe" {
                        let msg = call
                            .arguments
                            .get("message")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string();
                        session.steer(msg.clone());
                        session.submit_tool_result(
                            &call.call_id,
                            serde_json::json!({ "steered": msg }).to_string(),
                            false,
                        );
                        // After a steer barrier fires, break out of the batch loop:
                        // remaining unstarted tools were already cancelled by the engine.
                        break;
                    } else if call.name == "echo" {
                        let val = call
                            .arguments
                            .get("value")
                            .cloned()
                            .unwrap_or(serde_json::Value::Null);
                        session.submit_tool_result(
                            &call.call_id,
                            serde_json::json!({ "echoed": val }).to_string(),
                            false,
                        );
                    } else {
                        panic!("unexpected tool in conformance harness: {}", call.name);
                    }
                }
            }
            NextAction::Done { .. } => return session.event_log().to_vec(),
            other => panic!("unexpected action in conformance scenario: {other:?}"),
        }
    }
    panic!("scenario exceeded 32 step iterations");
}

struct ScenarioSpec {
    name: &'static str,
    prompt: &'static str,
    scripts: Vec<String>,
}

fn five_scenarios() -> Vec<ScenarioSpec> {
    vec![
        ScenarioSpec {
            name: "single_text",
            prompt: "打个招呼",
            scripts: vec![sse_text(&["你好", "，Hearth！"], "stop")],
        },
        ScenarioSpec {
            name: "single_tool",
            prompt: "echo 一下",
            scripts: vec![
                sse_tool_calls(&[(0, "call_1", "echo", r#"{"value":"hi"}"#)]),
                sse_text(&["done"], "stop"),
            ],
        },
        ScenarioSpec {
            name: "parallel_double_tool",
            prompt: "并发跑两个 echo",
            scripts: vec![
                sse_tool_calls(&[
                    (0, "call_1", "echo", r#"{"value":"a"}"#),
                    (1, "call_2", "echo", r#"{"value":"b"}"#),
                ]),
                sse_text(&["both done"], "stop"),
            ],
        },
        ScenarioSpec {
            name: "max_tokens_truncation",
            prompt: "回答到一半被截断",
            scripts: vec![sse_text(&["partial answer that got cut"], "length")],
        },
        ScenarioSpec {
            name: "mid_flight_steer",
            prompt: "并发工具期间转向",
            scripts: vec![
                sse_tool_calls(&[
                    (0, "call_1", "steer_probe", r#"{"message":"立即终止"}"#),
                    (1, "call_2", "steer_probe", r#"{"message":"永远不会执行"}"#),
                ]),
                sse_text(&["已转向"], "stop"),
            ],
        },
    ]
}

const FIXTURE_PATH: &str = "tests/fixtures/baseline.events.json";

#[derive(serde::Serialize, serde::Deserialize)]
struct Baseline {
    scenarios: Vec<ScenarioBaseline>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ScenarioBaseline {
    name: String,
    events_json: String,
}

fn canonical(events: &[SessionEvent]) -> String {
    let val = serde_json::to_value(events).expect("events must serialize");
    serde_json::to_string(&val).expect("canonical JSON")
}

#[test]
fn five_baseline_scenarios_replay_byte_exact() {
    let mut generated = Baseline {
        scenarios: Vec::new(),
    };
    for spec in five_scenarios() {
        let events = run_scripted_scenario(spec.prompt, spec.scripts);
        generated.scenarios.push(ScenarioBaseline {
            name: spec.name.to_string(),
            events_json: canonical(&events),
        });
    }

    let fixture_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE_PATH);
    if std::env::var("HEARTH_REGEN_BASELINE").as_deref() == Ok("1") {
        if let Some(parent) = fixture_path.parent() {
            std::fs::create_dir_all(parent).expect("create fixtures dir");
        }
        std::fs::write(
            &fixture_path,
            serde_json::to_string_pretty(&generated).unwrap(),
        )
        .expect("write baseline fixture");
        return;
    }

    let content = std::fs::read_to_string(&fixture_path).unwrap_or_else(|e| {
        panic!(
            "cannot read {}: {e} — run HEARTH_REGEN_BASELINE=1 cargo test -p hearth-core --test conformance",
            fixture_path.display()
        )
    });
    let pinned: Baseline = serde_json::from_str(&content).expect("parse baseline fixture");
    assert_eq!(pinned.scenarios.len(), generated.scenarios.len());
    for (p, g) in pinned.scenarios.iter().zip(generated.scenarios.iter()) {
        assert_eq!(p.name, g.name);
        assert_eq!(
            p.events_json, g.events_json,
            "scenario `{}` drifted from pinned baseline",
            p.name
        );
    }
}

#[test]
fn steer_barrier_cancels_remaining_tool_and_splices_once() {
    let spec = five_scenarios()
        .into_iter()
        .find(|s| s.name == "mid_flight_steer")
        .unwrap();
    let events = run_scripted_scenario(spec.prompt, spec.scripts);

    let splices: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::InboxSpliced {
                kind: InboxKind::Steer,
                message,
            } => Some(message.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(splices, vec!["立即终止"]);

    let cancelled_call_2 = events.iter().any(|e| {
        matches!(
            e,
            SessionEvent::ToolCallCompleted {
                call_id,
                output,
                is_error: true,
            } if call_id == "call_2" && output.get("cancelled") == Some(&serde_json::json!(true))
        )
    });
    assert!(cancelled_call_2, "call_2 must be cancelled at steer barrier");
}

#[test]
fn max_tokens_truncation_is_preserved_verbatim() {
    let spec = five_scenarios()
        .into_iter()
        .find(|s| s.name == "max_tokens_truncation")
        .unwrap();
    let events = run_scripted_scenario(spec.prompt, spec.scripts);
    assert!(events.iter().any(|e| matches!(
        e,
        SessionEvent::TurnEnd {
            finish_reason: FinishReason::MaxTokens,
            ..
        }
    )));
}

#[test]
fn ask_user_suspends_serializes_and_resumes_cleanly() {
    let mut s = AgentSession::new(base_config());
    s.push_user_message("帮我选方案".into());
    let req1 = match s.step().action {
        NextAction::SendHttp { request } => request,
        other => panic!("expected SendHttp, got {other:?}"),
    };
    let ask_sse = sse_tool_calls(&[(
        0,
        "call_ask",
        "ask_user",
        r#"{"prompt":"选哪个?","options":["A","B"]}"#,
    )]);
    s.feed_sse_bytes(&req1.req_id, ask_sse.as_bytes());
    s.finish_http(&req1.req_id, 200, None);

    let question = match s.step().action {
        NextAction::WaitUserQuestion { question } => question,
        other => panic!("expected WaitUserQuestion, got {other:?}"),
    };
    assert_eq!(question.id, "q0");
    assert_eq!(question.prompt, "选哪个?");
    assert_eq!(question.options, vec!["A", "B"]);

    // Survive mobile background kill via JSON snapshot.
    let snap = s.to_json().unwrap();
    let mut restored = AgentSession::from_json(&snap).unwrap();
    assert!(!restored.submit_user_answer("wrong_id", "A".into()));
    assert!(restored.submit_user_answer("q0", "B".into()));
    assert!(!restored.submit_user_answer("q0", "A".into()));

    let req2 = match restored.step().action {
        NextAction::SendHttp { request } => request,
        other => panic!("expected second SendHttp, got {other:?}"),
    };
    let done_sse = sse_text(&["好的，采用方案 B"], "stop");
    restored.feed_sse_bytes(&req2.req_id, done_sse.as_bytes());
    restored.finish_http(&req2.req_id, 200, None);

    match restored.step().action {
        NextAction::Done { final_text, .. } => assert_eq!(final_text, "好的，采用方案 B"),
        other => panic!("expected Done, got {other:?}"),
    }
}

#[test]
fn skill_progressive_disclosure_injects_l1_and_resolves_l2_in_process() {
    let mut s = AgentSession::new(base_config());
    s.register_skill_markdown(
        "---\nname: deploy-guide\ndescription: Release checklist\nwhenToUse: before shipping\n---\n# Full Deploy Steps\n1. Run tests\n",
    );
    s.register_skill_markdown(
        "---\nname: human-only\ndescription: Secret\ndisable-model-invocation: true\n---\n# Secret\n",
    );

    s.push_user_message("准备发布".into());
    let req1 = match s.step().action {
        NextAction::SendHttp { request } => request,
        other => panic!("expected SendHttp, got {other:?}"),
    };
    // Level 1: `<available_skills>` injected into system prompt; disabled skill excluded; `skill` tool advertised.
    assert!(req1.body.contains("<available_skills>"));
    assert!(req1.body.contains("deploy-guide: Release checklist"));
    assert!(!req1.body.contains("human-only"));
    assert!(req1.body.contains(r#""name":"skill""#));

    // Level 2: model calls `skill("deploy-guide")` -> resolved in-process without returning `RunTools`.
    let skill_sse = sse_tool_calls(&[(0, "call_sk", "skill", r#"{"name":"deploy-guide"}"#)]);
    s.feed_sse_bytes(&req1.req_id, skill_sse.as_bytes());
    s.finish_http(&req1.req_id, 200, None);

    let req2 = match s.step().action {
        NextAction::SendHttp { request } => request,
        other => panic!("expected immediate next SendHttp after in-process skill read, got {other:?}"),
    };
    assert!(req2.body.contains("Full Deploy Steps"));

    let final_sse = sse_text(&["已读取发布指南"], "stop");
    s.feed_sse_bytes(&req2.req_id, final_sse.as_bytes());
    s.finish_http(&req2.req_id, 200, None);
    match s.step().action {
        NextAction::Done { final_text, .. } => assert_eq!(final_text, "已读取发布指南"),
        other => panic!("expected Done, got {other:?}"),
    }
}
