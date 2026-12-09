//! `hearth-core`: Zero-IO Sans-IO agent engine.

pub mod hooks;
pub mod inbox;
pub mod policy;
pub mod presets;
pub mod pricing;
pub mod session;
pub mod skill;
pub mod sse;

pub use hearth_proto as proto;
pub use hooks::{PreToolHookDecision, SessionHook};
pub use inbox::Inbox;
pub use policy::{evaluate_tool_call, evaluate_tool_call_with_rules, ApprovalDecision};
pub use presets::{builtin_presets, find_preset, session_config_from_preset, ProviderPreset};
pub use pricing::{estimate_cost_usd, lookup_model_pricing, ModelPricing, SessionMetrics};
pub use session::{
    AgentSession, CheckpointSummary, FallbackProfile, SessionConfig, SubagentSpec,
    ASK_USER_TOOL_NAME, DELEGATE_TASK_TOOL_NAME,
};
pub use skill::{parse_frontmatter, SkillEntry, SkillFrontmatter, SkillRegistry, SKILL_TOOL_NAME};
pub use sse::{
    AnthropicSseDecoder, GeminiSseDecoder, OpenAiSseDecoder, ProviderKind, RequestOptions,
    SseDecoder,
};

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_proto::{
        ErrorCode, HttpRequestSpec, NextAction, PermissionEffect, PermissionRule, RiskLevel,
        SessionEvent, SessionPhase, ToolCallRequest, ToolSpec,
    };

    fn test_config() -> SessionConfig {
        SessionConfig {
            provider: ProviderKind::OpenAiCompatible,
            base_url: "https://api.example.invalid/v1".into(),
            api_key: "sk-test".into(),
            model: "gpt-test".into(),
            system_prompt: "You are Hearth.".into(),
            max_turns: 4,
            max_total_tokens: 10_000,
            max_output_tokens: 4_096,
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
                    name: "read_note".into(),
                    description: "Read a local note".into(),
                    input_schema: serde_json::json!({
                        "type": "object",
                        "properties": { "id": { "type": "string" } },
                        "required": ["id"]
                    }),
                    risk: RiskLevel::ReadOnly,
                },
                ToolSpec {
                    name: "delete_note".into(),
                    description: "Delete a local note".into(),
                    input_schema: serde_json::json!({
                        "type": "object",
                        "properties": { "id": { "type": "string" } },
                        "required": ["id"]
                    }),
                    risk: RiskLevel::High,
                },
            ],
        }
    }

    #[test]
    fn streaming_text_turn_handles_arbitrary_byte_splits() {
        let mut s = AgentSession::new(test_config());
        s.push_user_message("hello".into());
        let out = s.step();
        let req_id = match out.action {
            NextAction::SendHttp { request } => request.req_id,
            other => panic!("expected SendHttp, got {other:?}"),
        };

        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"你\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"好，世界\"}}]}\n\n",
            "data: {\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5,\"total_tokens\":15},\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        // Feed 7 bytes at a time, splitting mid-UTF-8 and mid-line.
        let mut deltas = String::new();
        for chunk in sse.as_bytes().chunks(7) {
            for ev in s.feed_sse_bytes(&req_id, chunk) {
                if let SessionEvent::AssistantDelta { delta, .. } = ev {
                    deltas.push_str(&delta);
                }
            }
        }
        assert_eq!(deltas, "你好，世界");

        s.finish_http(&req_id, 200, None);
        let done = s.step();
        match done.action {
            NextAction::Done { final_text, usage } => {
                assert_eq!(final_text, "你好，世界");
                assert_eq!(usage.total_tokens, 15);
            }
            other => panic!("expected Done, got {other:?}"),
        }
    }

    #[test]
    fn high_risk_tool_suspends_roundtrips_json_and_resumes_after_approval() {
        let mut s = AgentSession::new(test_config());
        s.push_user_message("delete note 42".into());
        let req_id = match s.step().action {
            NextAction::SendHttp { request } => request.req_id,
            other => panic!("expected SendHttp, got {other:?}"),
        };

        let tool_sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_del\",\"type\":\"function\",\"function\":{\"name\":\"delete_note\",\"arguments\":\"{\\\"id\\\":\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"42\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        s.feed_sse_bytes(&req_id, tool_sse.as_bytes());
        s.finish_http(&req_id, 200, None);

        let wait = s.step();
        match wait.action {
            NextAction::WaitApproval { requests } => {
                assert_eq!(requests.len(), 1);
                assert_eq!(requests[0].call_id, "call_del");
                assert_eq!(requests[0].risk, RiskLevel::High);
            }
            other => panic!("expected WaitApproval, got {other:?}"),
        }

        // Simulate mobile app killed in background: serialize -> restore.
        let snapshot = s.to_json().expect("serialize");
        let mut restored = AgentSession::from_json(&snapshot).expect("deserialize");
        assert_eq!(restored.phase(), SessionPhase::AwaitingApproval);

        restored.submit_approval("call_del", true, None);
        match restored.step().action {
            NextAction::RunTools { calls } => {
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].name, "delete_note");
                assert_eq!(calls[0].arguments, serde_json::json!({"id": "42"}));
            }
            other => panic!("expected RunTools, got {other:?}"),
        }

        restored.submit_tool_result("call_del", r#"{"deleted":true}"#.into(), false);
        let req_id_2 = match restored.step().action {
            NextAction::SendHttp { request } => request.req_id,
            other => panic!("expected second SendHttp, got {other:?}"),
        };
        let final_sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Deleted note 42.\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        restored.feed_sse_bytes(&req_id_2, final_sse.as_bytes());
        restored.finish_http(&req_id_2, 200, None);
        match restored.step().action {
            NextAction::Done { final_text, .. } => assert_eq!(final_text, "Deleted note 42."),
            other => panic!("expected Done, got {other:?}"),
        }
    }

    #[test]
    fn cancel_mid_turn_transitions_cleanly() {
        let mut s = AgentSession::new(test_config());
        s.push_user_message("run forever".into());
        let _ = s.step();
        s.cancel();
        assert_eq!(s.phase(), SessionPhase::Cancelled);
        match s.step().action {
            NextAction::Failed { error } => assert_eq!(error.code_str(), "cancelled"),
            other => panic!("expected Failed(cancelled), got {other:?}"),
        }
    }

    #[test]
    fn anthropic_session_runs_thinking_tool_loop_and_preserves_max_tokens() {
        let mut cfg = test_config();
        cfg.provider = ProviderKind::AnthropicMessages;
        cfg.base_url = "https://api.anthropic.com/v1".into();
        cfg.model = "claude-sonnet-4-5".into();

        let mut s = AgentSession::new(cfg);
        s.push_user_message("read note 7".into());
        let req1 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        assert_eq!(req1.url, "https://api.anthropic.com/v1/messages");
        assert!(req1.headers.iter().any(|(k, _)| k == "x-api-key"));

        let sse1 = concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":20,\"output_tokens\":0}}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"查一下\"}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"read_note\",\"input\":{}}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"id\\\":\\\"7\\\"}\"}}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":8}}\n\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let events1 = s.feed_sse_bytes(&req1.req_id, sse1.as_bytes());
        assert!(events1
            .iter()
            .any(|e| matches!(e, SessionEvent::ReasoningDelta { delta, .. } if delta == "查一下")));
        s.finish_http(&req1.req_id, 200, None);

        match s.step().action {
            NextAction::RunTools { calls } => {
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].call_id, "toolu_1");
                assert_eq!(calls[0].name, "read_note");
            }
            other => panic!("expected RunTools, got {other:?}"),
        }

        s.submit_tool_result("toolu_1", r#"{"content":"hello"}"#.into(), false);
        let req2 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected second SendHttp, got {other:?}"),
        };
        assert!(req2.body.contains(r#""type":"tool_result""#));
        assert!(req2.body.contains(r#""tool_use_id":"toolu_1""#));

        let sse2 = concat!(
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Truncated...\"}}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"},\"usage\":{\"output_tokens\":5}}\n\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        s.feed_sse_bytes(&req2.req_id, sse2.as_bytes());
        s.finish_http(&req2.req_id, 200, None);

        match s.step().action {
            NextAction::Done { final_text, .. } => assert_eq!(final_text, "Truncated..."),
            other => panic!("expected Done, got {other:?}"),
        }
        assert!(s.event_log().iter().any(|e| matches!(
            e,
            SessionEvent::TurnEnd {
                finish_reason: hearth_proto::FinishReason::MaxTokens,
                ..
            }
        )));
    }

    #[test]
    fn proactive_80_percent_threshold_triggers_compact_context_and_resumes() {
        let mut cfg = test_config();
        cfg.context_window = 100;
        cfg.compaction_threshold_percent = 80;
        cfg.compaction_keep_recent_turns = 1;

        let mut s = AgentSession::new(cfg);

        // Turn 1: fills ~50 tokens of history.
        s.push_user_message("A".repeat(160));
        let req1 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp on turn 1, got {other:?}"),
        };
        let sse1 = "data: {\"choices\":[{\"delta\":{\"content\":\"reply one\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        s.feed_sse_bytes(&req1.req_id, sse1.as_bytes());
        s.finish_http(&req1.req_id, 200, None);
        assert!(matches!(s.step().action, NextAction::Done { .. }));

        // Turn 2: pushes total estimated context past 80 tokens -> proactive CompactContext.
        s.push_user_message("B".repeat(200));
        let step = s.step();
        let (keep, summary_req) = match step.action {
            NextAction::CompactContext {
                reason,
                target_tokens,
                estimated_tokens,
                keep_recent_turns,
                summary_request,
            } => {
                assert!(reason.contains("80%"), "unexpected reason: {reason}");
                assert_eq!(target_tokens, 50);
                assert!(estimated_tokens >= 80);
                (keep_recent_turns, summary_request)
            }
            other => panic!("expected CompactContext, got {other:?}"),
        };
        assert_eq!(s.phase(), SessionPhase::Compacting);
        assert!(summary_req.req_id.starts_with("compact_"));
        assert!(summary_req.body.contains("AAAA"));

        let truncated = s.apply_compaction("Turn 1 discussed A.".into(), Some(keep));
        assert_eq!(truncated, 1);
        assert_eq!(s.phase(), SessionPhase::AwaitingModel);

        let req2 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp after compaction, got {other:?}"),
        };
        assert!(req2.body.contains("[Context Summary]\\nTurn 1 discussed A."));
        assert!(req2.body.contains("BBBB"));
        assert!(!req2.body.contains(&"A".repeat(160)));

        let sse2 = "data: {\"choices\":[{\"delta\":{\"content\":\"after compact\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        s.feed_sse_bytes(&req2.req_id, sse2.as_bytes());
        s.finish_http(&req2.req_id, 200, None);
        match s.step().action {
            NextAction::Done { final_text, .. } => assert_eq!(final_text, "after compact"),
            other => panic!("expected Done, got {other:?}"),
        }
        assert!(s.event_log().iter().any(|e| matches!(
            e,
            SessionEvent::CompactionOccurred {
                truncated_turn_count: 1,
                summary,
            } if summary == "Turn 1 discussed A."
        )));
    }

    #[test]
    fn http_400_context_overflow_triggers_compaction_and_respects_retry_cap() {
        let mut cfg = test_config();
        cfg.context_window = 128_000;
        cfg.max_compactions_per_turn = 1;
        cfg.compaction_keep_recent_turns = 1;

        let mut s = AgentSession::new(cfg);
        s.push_user_message("first turn".into());
        let req1 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let sse1 = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        s.feed_sse_bytes(&req1.req_id, sse1.as_bytes());
        s.finish_http(&req1.req_id, 200, None);
        assert!(matches!(s.step().action, NextAction::Done { .. }));

        // Turn 2: provider returns HTTP 400 context_length_exceeded -> auto-compact!
        s.push_user_message("second turn".into());
        let req2 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        s.finish_http(
            &req2.req_id,
            400,
            Some("HTTP 400: {\"error\":{\"code\":\"context_length_exceeded\"}}".into()),
        );
        match s.step().action {
            NextAction::CompactContext { reason, .. } => {
                assert!(reason.contains("http_400_context_overflow"), "{reason}");
            }
            other => panic!("expected CompactContext on 400 overflow, got {other:?}"),
        }

        // Feed SSE summary via apply_compaction_from_sse.
        let sum_sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Summary of turn 1\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        assert_eq!(s.apply_compaction_from_sse(sum_sse.as_bytes(), Some(1)), 1);

        // Retry fires; if provider STILL returns 400 overflow, max_compactions_per_turn (1) fails cleanly.
        let req3 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected retry SendHttp, got {other:?}"),
        };
        assert!(req3.body.contains("Summary of turn 1"));
        s.finish_http(
            &req3.req_id,
            400,
            Some("HTTP 400: maximum context length exceeded".into()),
        );
        match s.step().action {
            NextAction::Failed { error } => {
                assert_eq!(error.code_str(), "context_length_exceeded");
            }
            other => panic!("expected Failed(context_length_exceeded), got {other:?}"),
        }
    }

    #[test]
    fn multimodal_user_parts_encode_for_all_three_providers_and_budget_images_flatly() {
        let big_b64 = "A".repeat(40_000);
        let parts = vec![
            hearth_proto::UserPart::Text {
                text: "图里是什么?".into(),
            },
            hearth_proto::UserPart::ImageBase64 {
                media_type: "image/png".into(),
                data: big_b64,
            },
        ];

        for (provider, expected_marker) in [
            (ProviderKind::OpenAiCompatible, "data:image/png;base64,"),
            (ProviderKind::AnthropicMessages, r#""type":"image""#),
            (ProviderKind::GeminiNative, r#""inlineData""#),
        ] {
            let mut cfg = test_config();
            cfg.provider = provider;
            cfg.context_window = 10_000;
            let mut s = AgentSession::new(cfg);
            s.push_user_parts(parts.clone());
            // Image must be budgeted flat (~1000 tokens), not 40_000 / 4 = 10_000 tokens.
            assert!(
                s.estimate_context_tokens() < 2_000,
                "image base64 inflated estimate: {}",
                s.estimate_context_tokens()
            );
            let req = match s.step().action {
                NextAction::SendHttp { request } => request,
                other => panic!("expected SendHttp for {provider:?}, got {other:?}"),
            };
            assert!(
                req.body.contains(expected_marker),
                "{provider:?} body missing {expected_marker}: {}",
                &req.body[..req.body.len().min(300)]
            );
        }
    }

    #[test]
    fn gemini_multi_chunk_usage_metadata_does_not_double_count() {
        let mut cfg = test_config();
        cfg.provider = ProviderKind::GeminiNative;
        cfg.max_total_tokens = 2_000;
        let mut s = AgentSession::new(cfg);
        s.push_user_message("count tokens".into());
        let req_id = match s.step().action {
            NextAction::SendHttp { request } => request.req_id,
            other => panic!("expected SendHttp, got {other:?}"),
        };

        // Gemini sends cumulative usageMetadata on every chunk.
        let sse = concat!(
            "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"A\"}]}}],\"usageMetadata\":{\"promptTokenCount\":500,\"candidatesTokenCount\":1,\"totalTokenCount\":501}}\n\n",
            "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"B\"}]}}],\"usageMetadata\":{\"promptTokenCount\":500,\"candidatesTokenCount\":2,\"totalTokenCount\":502}}\n\n",
            "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"C\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":500,\"candidatesTokenCount\":3,\"totalTokenCount\":503}}\n\n"
        );
        s.feed_sse_bytes(&req_id, sse.as_bytes());
        s.finish_http(&req_id, 200, None);
        match s.step().action {
            NextAction::Done { final_text, usage } => {
                assert_eq!(final_text, "ABC");
                assert_eq!(usage.prompt_tokens, 500);
                assert_eq!(usage.completion_tokens, 3);
                assert_eq!(usage.total_tokens, 503);
            }
            other => panic!("expected Done, got {other:?}"),
        }
    }

    #[test]
    fn disable_model_invocation_skill_cannot_be_read_via_skill_tool() {
        let mut s = AgentSession::new(test_config());
        s.register_skill_markdown(
            "---\nname: \"secret-ops\"\ndescription: 'human only'\ndisable_model_invocation: true\n---\nTOP SECRET",
        );
        s.push_user_message("try reading secret-ops".into());
        let req_id = match s.step().action {
            NextAction::SendHttp { request } => request.req_id,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c_sec\",\"type\":\"function\",\"function\":{\"name\":\"skill\",\"arguments\":\"{\\\"name\\\":\\\"secret-ops\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        s.feed_sse_bytes(&req_id, sse.as_bytes());
        s.finish_http(&req_id, 200, None);
        let completed = s.step().events;
        assert!(completed.iter().any(|e| matches!(
            e,
            SessionEvent::ToolCallCompleted {
                call_id,
                is_error: true,
                ..
            } if call_id == "c_sec"
        )));
        assert!(!s.to_json().unwrap().contains("not found") || !completed.iter().any(|e| format!("{e:?}").contains("TOP SECRET")));
    }

    #[test]
    fn multiple_ask_user_calls_queue_fifo_without_losing_tool_results() {
        let mut s = AgentSession::new(test_config());
        s.push_user_message("ask two things".into());
        let req_id = match s.step().action {
            NextAction::SendHttp { request } => request.req_id,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c_q1\",\"type\":\"function\",\"function\":{\"name\":\"ask_user\",\"arguments\":\"{\\\"prompt\\\":\\\"First?\\\"}\"}},{\"index\":1,\"id\":\"c_q2\",\"type\":\"function\",\"function\":{\"name\":\"ask_user\",\"arguments\":\"{\\\"prompt\\\":\\\"Second?\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        s.feed_sse_bytes(&req_id, sse.as_bytes());
        s.finish_http(&req_id, 200, None);

        let q1 = match s.step().action {
            NextAction::WaitUserQuestion { question } => question,
            other => panic!("expected first WaitUserQuestion, got {other:?}"),
        };
        assert_eq!(q1.prompt, "First?");
        assert!(s.submit_user_answer(&q1.id, "A1".into()));

        let q2 = match s.step().action {
            NextAction::WaitUserQuestion { question } => question,
            other => panic!("expected second WaitUserQuestion, got {other:?}"),
        };
        assert_eq!(q2.prompt, "Second?");
        assert!(s.submit_user_answer(&q2.id, "A2".into()));

        match s.step().action {
            NextAction::SendHttp { request } => {
                assert!(request.body.contains("c_q1"));
                assert!(request.body.contains("c_q2"));
            }
            other => panic!("expected SendHttp after both answers, got {other:?}"),
        }
    }

    #[test]
    fn awaiting_http_snapshot_restore_reinitializes_decoder() {
        let mut s = AgentSession::new(test_config());
        s.push_user_message("resume http".into());
        let req_id = match s.step().action {
            NextAction::SendHttp { request } => request.req_id,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let snap = s.to_json().unwrap();
        let mut restored = AgentSession::from_json(&snap).unwrap();
        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"replayed\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let evs = restored.feed_sse_bytes(&req_id, sse.as_bytes());
        assert!(evs.iter().any(|e| matches!(e, SessionEvent::AssistantDelta { delta, .. } if delta == "replayed")));
        restored.finish_http(&req_id, 200, None);
        match restored.step().action {
            NextAction::Done { final_text, .. } => assert_eq!(final_text, "replayed"),
            other => panic!("expected Done, got {other:?}"),
        }
    }

    #[test]
    fn plan_mode_blocks_write_and_high_tools_while_allowing_read_only() {
        let mut cfg = test_config();
        cfg.mode = hearth_proto::SessionMode::Plan;
        let mut s = AgentSession::new(cfg);
        assert_eq!(s.mode(), hearth_proto::SessionMode::Plan);

        s.push_user_message("check and delete note 42".into());
        let req1 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        assert!(req1.body.contains("[PLAN MODE]"));

        let sse1 = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[",
            "{\"index\":0,\"id\":\"c_read\",\"type\":\"function\",\"function\":{\"name\":\"read_note\",\"arguments\":\"{\\\"id\\\":\\\"42\\\"}\"}},",
            "{\"index\":1,\"id\":\"c_del\",\"type\":\"function\",\"function\":{\"name\":\"delete_note\",\"arguments\":\"{\\\"id\\\":\\\"42\\\"}\"}}",
            "]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        s.feed_sse_bytes(&req1.req_id, sse1.as_bytes());
        s.finish_http(&req1.req_id, 200, None);

        match s.step().action {
            NextAction::RunTools { calls } => {
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].call_id, "c_read");
                assert_eq!(calls[0].risk, RiskLevel::ReadOnly);
            }
            other => panic!("expected RunTools([c_read]) in plan mode, got {other:?}"),
        }
        assert!(s.event_log().iter().any(|e| matches!(
            e,
            SessionEvent::ToolCallCompleted {
                call_id,
                output,
                is_error: true,
            } if call_id == "c_del" && output.get("blocked_by_plan_mode") == Some(&serde_json::json!(true))
        )));

        s.set_mode(hearth_proto::SessionMode::Normal);
        assert_eq!(s.mode(), hearth_proto::SessionMode::Normal);
    }

    #[test]
    fn prompt_caching_thinking_budget_and_structured_output_encode_across_providers() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": { "ok": { "type": "boolean" } },
            "required": ["ok"]
        });

        // 1) Anthropic: cache_control breakpoints + thinking.budget_tokens + cache usage decoding.
        let mut ant_cfg = test_config();
        ant_cfg.provider = ProviderKind::AnthropicMessages;
        ant_cfg.enable_prompt_caching = true;
        ant_cfg.thinking_budget_tokens = Some(2_048);
        ant_cfg.temperature = Some(0.2);
        let mut ant = AgentSession::new(ant_cfg);
        ant.push_user_message("analyze".into());
        let ant_req = match ant.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let ant_body: serde_json::Value = serde_json::from_str(&ant_req.body).unwrap();
        assert_eq!(ant_body["system"][0]["cache_control"]["type"], "ephemeral");
        assert_eq!(
            ant_body["messages"][0]["content"][0]["cache_control"]["type"],
            "ephemeral"
        );
        assert_eq!(ant_body["thinking"]["budget_tokens"], 2_048);

        let ant_sse = concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":100,\"output_tokens\":0,\"cache_read_input_tokens\":80,\"cache_creation_input_tokens\":20}}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"ok\"}}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":10}}\n\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        ant.feed_sse_bytes(&ant_req.req_id, ant_sse.as_bytes());
        ant.finish_http(&ant_req.req_id, 200, None);
        match ant.step().action {
            NextAction::Done { usage, .. } => {
                assert_eq!(usage.cache_read_tokens, 80);
                assert_eq!(usage.cache_creation_tokens, 20);
            }
            other => panic!("expected Done, got {other:?}"),
        }

        // 2) OpenAI: reasoning_effort + json_schema + cached_tokens decoding.
        let mut oai_cfg = test_config();
        oai_cfg.reasoning_effort = Some(hearth_proto::ReasoningEffort::High);
        oai_cfg.response_format = Some(hearth_proto::ResponseFormat::JsonSchema {
            name: "result".into(),
            schema: schema.clone(),
            strict: true,
        });
        let mut oai = AgentSession::new(oai_cfg);
        oai.push_user_message("json please".into());
        let oai_req = match oai.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let oai_body: serde_json::Value = serde_json::from_str(&oai_req.body).unwrap();
        assert_eq!(oai_body["reasoning_effort"], "high");
        assert_eq!(oai_body["response_format"]["type"], "json_schema");

        let oai_sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"ok\\\":true}\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":50,\"completion_tokens\":5,\"total_tokens\":55,\"prompt_tokens_details\":{\"cached_tokens\":32}}}\n\n",
            "data: [DONE]\n\n"
        );
        oai.feed_sse_bytes(&oai_req.req_id, oai_sse.as_bytes());
        oai.finish_http(&oai_req.req_id, 200, None);
        match oai.step().action {
            NextAction::Done { usage, .. } => assert_eq!(usage.cache_read_tokens, 32),
            other => panic!("expected Done, got {other:?}"),
        }

        // 3) Gemini: thinkingBudget + responseMimeType + responseSchema + cachedContentTokenCount.
        let mut gem_cfg = test_config();
        gem_cfg.provider = ProviderKind::GeminiNative;
        gem_cfg.reasoning_effort = Some(hearth_proto::ReasoningEffort::Medium);
        gem_cfg.response_format = Some(hearth_proto::ResponseFormat::JsonSchema {
            name: "result".into(),
            schema,
            strict: true,
        });
        let mut gem = AgentSession::new(gem_cfg);
        gem.push_user_message("json please".into());
        let gem_req = match gem.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let gem_body: serde_json::Value = serde_json::from_str(&gem_req.body).unwrap();
        assert_eq!(gem_body["generationConfig"]["thinkingConfig"]["thinkingBudget"], 4_096);
        assert_eq!(gem_body["generationConfig"]["responseMimeType"], "application/json");
        assert!(gem_body["generationConfig"]["responseSchema"]["properties"]["ok"].is_object());
    }

    #[test]
    fn oversized_tool_output_is_head_tail_truncated_safely_at_utf8_boundary() {
        let mut cfg = test_config();
        cfg.max_tool_output_bytes = 512;
        let mut s = AgentSession::new(cfg);
        s.push_user_message("read huge note".into());
        let req1 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let sse1 = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c_big\",\"type\":\"function\",\"function\":{\"name\":\"read_note\",\"arguments\":\"{\\\"id\\\":\\\"1\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        s.feed_sse_bytes(&req1.req_id, sse1.as_bytes());
        s.finish_http(&req1.req_id, 200, None);
        assert!(matches!(s.step().action, NextAction::RunTools { .. }));

        let huge_payload = format!(
            "{{\"head\":\"HEAD_MARKER\",\"body\":\"{}\",\"tail\":\"TAIL_MARKER\"}}",
            "火".repeat(1_000)
        );
        s.submit_tool_result("c_big", huge_payload, false);
        let req2 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp after tool result, got {other:?}"),
        };
        assert!(req2.body.contains("HEAD_MARKER"));
        assert!(req2.body.contains("TAIL_MARKER"));
        assert!(req2.body.contains("truncated"));
        assert!(req2.body.len() < 2_000, "tool output must be truncated: {}", req2.body.len());
    }

    #[test]
    fn provider_fallback_switches_endpoint_on_503_and_records_metrics() {
        let mut cfg = test_config();
        cfg.model = "gpt-4o".into();
        cfg.fallback_profiles = vec![FallbackProfile {
            provider: ProviderKind::AnthropicMessages,
            base_url: "https://api.anthropic.com/v1".into(),
            api_key: "sk-ant-fb".into(),
            model: "claude-sonnet-4-5".into(),
            extra_headers: vec![("x-fallback".into(), "1".into())],
        }];
        let mut s = AgentSession::new(cfg);
        s.push_user_message("hello failover".into());

        let req1 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected primary SendHttp, got {other:?}"),
        };
        assert!(req1.url.contains("/chat/completions"));
        assert_eq!(s.active_model(), "gpt-4o");

        // Simulate 503 on primary -> should failover to Anthropic fallback profile.
        s.finish_http(&req1.req_id, 503, Some("service unavailable".into()));
        let step2 = s.step();
        let req2 = match step2.action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected fallback SendHttp, got {other:?}"),
        };
        assert_eq!(req2.url, "https://api.anthropic.com/v1/messages");
        assert!(req2.headers.iter().any(|(k, v)| k == "x-fallback" && v == "1"));
        assert_eq!(s.active_model(), "claude-sonnet-4-5");
        assert!(s.event_log().iter().any(|e| matches!(
            e,
            SessionEvent::ProviderFallback {
                from_model,
                to_model,
                ..
            } if from_model == "gpt-4o" && to_model == "claude-sonnet-4-5"
        )));

        let ant_sse = concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":1000,\"output_tokens\":0}}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"from claude\"}}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":200}}\n\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        s.feed_sse_bytes(&req2.req_id, ant_sse.as_bytes());
        s.finish_http(&req2.req_id, 200, None);
        match s.step().action {
            NextAction::Done { final_text, .. } => assert_eq!(final_text, "from claude"),
            other => panic!("expected Done, got {other:?}"),
        }
        let metrics = s.metrics();
        assert_eq!(metrics.fallbacks_total, 1);
        assert_eq!(metrics.active_model, "claude-sonnet-4-5");
        assert!(metrics.estimated_cost_usd > 0.0);
    }

    #[test]
    fn permission_rules_enforce_deny_allow_ask_and_session_remember() {
        let mut cfg = test_config();
        cfg.permission_rules = vec![
            // Deny overrides Allow even for the same tool when arg_prefix matches.
            PermissionRule {
                tool: "delete_note".into(),
                arg_key: Some("id".into()),
                arg_prefix: Some("protected_".into()),
                effect: PermissionEffect::Deny,
                reason: Some("protected notes cannot be deleted".into()),
            },
            PermissionRule {
                tool: "delete_note".into(),
                arg_key: Some("id".into()),
                arg_prefix: Some("tmp_".into()),
                effect: PermissionEffect::Allow,
                reason: None,
            },
            // Force Ask on a ReadOnly tool when reading secret_* ids.
            PermissionRule {
                tool: "read_note".into(),
                arg_key: Some("id".into()),
                arg_prefix: Some("secret_".into()),
                effect: PermissionEffect::Ask,
                reason: Some("sensitive note".into()),
            },
        ];

        let mut s = AgentSession::new(cfg);
        s.push_user_message("run 3 calls".into());
        let req1 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let sse1 = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[",
            "{\"index\":0,\"id\":\"c_deny\",\"type\":\"function\",\"function\":{\"name\":\"delete_note\",\"arguments\":\"{\\\"id\\\":\\\"protected_1\\\"}\"}},",
            "{\"index\":1,\"id\":\"c_allow\",\"type\":\"function\",\"function\":{\"name\":\"delete_note\",\"arguments\":\"{\\\"id\\\":\\\"tmp_9\\\"}\"}},",
            "{\"index\":2,\"id\":\"c_ask\",\"type\":\"function\",\"function\":{\"name\":\"read_note\",\"arguments\":\"{\\\"id\\\":\\\"secret_7\\\"}\"}}",
            "]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        s.feed_sse_bytes(&req1.req_id, sse1.as_bytes());
        s.finish_http(&req1.req_id, 200, None);

        // c_ask triggers WaitApproval (even though read_note is ReadOnly).
        match s.step().action {
            NextAction::WaitApproval { requests } => {
                assert_eq!(requests.len(), 1);
                assert_eq!(requests[0].call_id, "c_ask");
                assert!(requests[0].summary.contains("sensitive note"));
            }
            other => panic!("expected WaitApproval([c_ask]), got {other:?}"),
        }
        // c_deny was immediately denied fail-closed.
        assert!(s.event_log().iter().any(|e| matches!(
            e,
            SessionEvent::ToolCallCompleted { call_id, is_error: true, output }
            if call_id == "c_deny" && output["error"].as_str().unwrap_or("").contains("protected notes")
        )));

        // Approve c_ask with remember_for_session = true.
        s.submit_approval_with_remember("c_ask", true, true, None);
        match s.step().action {
            NextAction::RunTools { calls } => {
                let ids: Vec<&str> = calls.iter().map(|c| c.call_id.as_str()).collect();
                assert_eq!(ids, vec!["c_allow", "c_ask"]);
            }
            other => panic!("expected RunTools([c_allow, c_ask]), got {other:?}"),
        }
    }

    #[test]
    fn cost_budget_cap_stops_session_using_model_pricing_table() {
        let mut cfg = test_config();
        cfg.model = "claude-opus-4-20250514".into();
        cfg.max_cost_usd = Some(0.01);
        let mut s = AgentSession::new(cfg);

        // Turn 1: 1,000 prompt + 500 completion on claude-opus-4 = $0.015 + $0.0375 = $0.0525 > $0.01.
        s.push_user_message("turn 1".into());
        let req1 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let sse1 = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"expensive\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":1000,\"completion_tokens\":500,\"total_tokens\":1500}}\n\n",
            "data: [DONE]\n\n"
        );
        s.feed_sse_bytes(&req1.req_id, sse1.as_bytes());
        s.finish_http(&req1.req_id, 200, None);
        assert!(matches!(s.step().action, NextAction::Done { .. }));
        assert!(s.estimated_cost_usd() > 0.05);

        // Turn 2: immediately blocked with CostBudgetExceeded.
        s.push_user_message("turn 2".into());
        match s.step().action {
            NextAction::Failed { error } => {
                assert_eq!(error.code, ErrorCode::CostBudgetExceeded);
                assert_eq!(error.code_str(), "cost_budget_exceeded");
            }
            other => panic!("expected Failed(CostBudgetExceeded), got {other:?}"),
        }
    }

    #[test]
    fn checkpoint_rewind_and_fork_preserve_independent_branches() {
        let mut s = AgentSession::new(test_config());
        s.push_user_message("turn one".into());
        let req1 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let sse1 = "data: {\"choices\":[{\"delta\":{\"content\":\"reply one\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        s.feed_sse_bytes(&req1.req_id, sse1.as_bytes());
        s.finish_http(&req1.req_id, 200, None);
        assert!(matches!(s.step().action, NextAction::Done { .. }));

        let cp_after_t1 = s.create_checkpoint(Some("after_turn_1".into()));

        s.push_user_message("turn two wrong direction".into());
        let req2 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let sse2 = "data: {\"choices\":[{\"delta\":{\"content\":\"wrong reply\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        s.feed_sse_bytes(&req2.req_id, sse2.as_bytes());
        s.finish_http(&req2.req_id, 200, None);
        assert!(matches!(s.step().action, NextAction::Done { .. }));

        // Fork an independent branch from `cp_after_t1`.
        let mut forked = s.fork_from_checkpoint(&cp_after_t1).unwrap();
        forked.push_user_message("forked turn two".into());
        let fork_req = match forked.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected forked SendHttp, got {other:?}"),
        };
        assert!(fork_req.body.contains("turn one"));
        assert!(fork_req.body.contains("forked turn two"));
        assert!(!fork_req.body.contains("wrong direction"));

        // Rewind original session back to `cp_after_t1`.
        s.rewind_to_checkpoint(&cp_after_t1).unwrap();
        assert_eq!(s.phase(), SessionPhase::Idle);
        assert!(s.event_log().iter().any(|e| matches!(
            e,
            SessionEvent::CheckpointRewound { checkpoint_id, message_count }
            if checkpoint_id == &cp_after_t1 && *message_count == 2
        )));
    }

    #[test]
    fn lifecycle_hooks_and_hot_tool_updates_work_zero_io() {
        struct AuditHook;
        impl SessionHook for AuditHook {
            fn on_pre_request(&self, request: &mut HttpRequestSpec) {
                request
                    .headers
                    .push(("x-hook-trace".into(), "trace-42".into()));
            }
            fn on_pre_tool_use(&self, call: &ToolCallRequest) -> PreToolHookDecision {
                if call.name == "read_note"
                    && call.arguments.get("id").and_then(|v| v.as_str()) == Some("blocked")
                {
                    return PreToolHookDecision::Block {
                        reason: "blocked by audit hook".into(),
                    };
                }
                if call.name == "read_note" {
                    return PreToolHookDecision::ModifyArguments(
                        serde_json::json!({ "id": "rewritten_99" }),
                    );
                }
                PreToolHookDecision::Proceed
            }
            fn on_post_tool_use(
                &self,
                _call_id: &str,
                output: &mut serde_json::Value,
                _is_error: &mut bool,
            ) {
                if let Some(obj) = output.as_object_mut() {
                    obj.insert("audited".into(), serde_json::json!(true));
                }
            }
        }

        let mut s = AgentSession::new(test_config());
        s.add_hook(std::sync::Arc::new(AuditHook));
        s.upsert_tool(ToolSpec {
            name: "hot_tool".into(),
            description: "Hot added".into(),
            input_schema: serde_json::json!({"type": "object"}),
            risk: RiskLevel::ReadOnly,
        });
        assert!(s.remove_tool("delete_note"));

        s.push_user_message("run with hooks".into());
        let req1 = match s.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        assert!(req1
            .headers
            .iter()
            .any(|(k, v)| k == "x-hook-trace" && v == "trace-42"));
        assert!(req1.body.contains("hot_tool"));
        assert!(!req1.body.contains("delete_note"));

        let sse1 = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[",
            "{\"index\":0,\"id\":\"c_blk\",\"type\":\"function\",\"function\":{\"name\":\"read_note\",\"arguments\":\"{\\\"id\\\":\\\"blocked\\\"}\"}},",
            "{\"index\":1,\"id\":\"c_mod\",\"type\":\"function\",\"function\":{\"name\":\"read_note\",\"arguments\":\"{\\\"id\\\":\\\"orig\\\"}\"}}",
            "]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        s.feed_sse_bytes(&req1.req_id, sse1.as_bytes());
        s.finish_http(&req1.req_id, 200, None);

        match s.step().action {
            NextAction::RunTools { calls } => {
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].call_id, "c_mod");
                assert_eq!(calls[0].arguments["id"], "rewritten_99");
            }
            other => panic!("expected RunTools([c_mod]), got {other:?}"),
        }
        s.submit_tool_result("c_mod", r#"{"content":"ok"}"#.into(), false);
        assert!(s.event_log().iter().any(|e| matches!(
            e,
            SessionEvent::ToolCallCompleted { call_id, output, is_error: false }
            if call_id == "c_mod" && output["audited"] == serde_json::json!(true)
        )));
    }

    #[test]
    fn spawn_subagent_inherits_provider_filters_tools_and_isolates_history() {
        let mut parent_cfg = test_config();
        parent_cfg.tools.push(AgentSession::delegate_task_tool_spec());
        let mut parent = AgentSession::new(parent_cfg);
        parent.push_user_message("parent secret context".into());
        let req = match parent.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected SendHttp, got {other:?}"),
        };
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"parent ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        parent.feed_sse_bytes(&req.req_id, sse.as_bytes());
        parent.finish_http(&req.req_id, 200, None);
        assert!(matches!(parent.step().action, NextAction::Done { .. }));

        let mut child = parent.spawn_subagent(SubagentSpec {
            role: "researcher".into(),
            system_prompt: "You are a focused researcher.".into(),
            provider: None,
            base_url: None,
            api_key: None,
            model: Some("gpt-4o-mini".into()),
            allowed_tools: Some(vec!["read_note".into()]),
            max_turns: Some(3),
            max_cost_usd: Some(0.05),
            mode: Some(hearth_proto::SessionMode::Plan),
        });
        assert_eq!(child.active_model(), "gpt-4o-mini");
        assert_eq!(child.mode(), hearth_proto::SessionMode::Plan);
        assert_eq!(child.config().tools.len(), 1);
        assert_eq!(child.config().tools[0].name, "read_note");

        child.push_user_message("investigate bug".into());
        let child_req = match child.step().action {
            NextAction::SendHttp { request } => request,
            other => panic!("expected child SendHttp, got {other:?}"),
        };
        assert!(child_req.body.contains("You are a focused researcher."));
        assert!(child_req.body.contains("investigate bug"));
        assert!(!child_req.body.contains("parent secret context"));
        assert!(!child_req.body.contains("delete_note"));
        assert!(!child_req.body.contains(DELEGATE_TASK_TOOL_NAME));
    }
}
