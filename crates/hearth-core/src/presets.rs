//! Declarative built-in Provider Preset Catalog (22 cloud, China-mainland, and local providers).

use crate::session::SessionConfig;
use crate::sse::ProviderKind;
use hearth_proto::{ErrorCode, ErrorInfo};
use serde::{Deserialize, Serialize};

/// Declarative descriptor for a supported LLM provider.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderPreset {
    pub id: String,
    pub display_name: String,
    pub protocol: ProviderKind,
    pub default_base_url: String,
    pub default_model: String,
    pub api_key_env: String,
    pub requires_api_key: bool,
    pub local: bool,
}

struct StaticPreset {
    id: &'static str,
    display_name: &'static str,
    protocol: ProviderKind,
    scheme: &'static str,
    host_path: &'static str,
    default_model: &'static str,
    api_key_env: &'static str,
    requires_api_key: bool,
    local: bool,
}

const PRESETS: &[StaticPreset] = &[
    // --- Core three native protocol families ---
    StaticPreset {
        id: "openai",
        display_name: "OpenAI",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.openai.com/v1",
        default_model: "gpt-4o-mini",
        api_key_env: "OPENAI_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "anthropic",
        display_name: "Anthropic Claude",
        protocol: ProviderKind::AnthropicMessages,
        scheme: "https",
        host_path: "api.anthropic.com/v1",
        default_model: "claude-sonnet-4-5",
        api_key_env: "ANTHROPIC_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "gemini",
        display_name: "Google Gemini",
        protocol: ProviderKind::GeminiNative,
        scheme: "https",
        host_path: "generativelanguage.googleapis.com/v1beta",
        default_model: "gemini-2.5-flash",
        api_key_env: "GEMINI_API_KEY",
        requires_api_key: true,
        local: false,
    },
    // --- Major global cloud & aggregator providers ---
    StaticPreset {
        id: "openrouter",
        display_name: "OpenRouter",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "openrouter.ai/api/v1",
        default_model: "anthropic/claude-sonnet-4-5",
        api_key_env: "OPENROUTER_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "xai",
        display_name: "xAI Grok",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.x.ai/v1",
        default_model: "grok-3-mini",
        api_key_env: "XAI_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "groq",
        display_name: "Groq",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.groq.com/openai/v1",
        default_model: "llama-3.3-70b-versatile",
        api_key_env: "GROQ_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "mistral",
        display_name: "Mistral AI",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.mistral.ai/v1",
        default_model: "mistral-small-latest",
        api_key_env: "MISTRAL_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "together",
        display_name: "Together AI",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.together.xyz/v1",
        default_model: "meta-llama/Llama-3.3-70B-Instruct-Turbo",
        api_key_env: "TOGETHER_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "fireworks",
        display_name: "Fireworks AI",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.fireworks.ai/inference/v1",
        default_model: "accounts/fireworks/models/deepseek-v3",
        api_key_env: "FIREWORKS_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "perplexity",
        display_name: "Perplexity",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.perplexity.ai",
        default_model: "sonar",
        api_key_env: "PERPLEXITY_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "cerebras",
        display_name: "Cerebras",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.cerebras.ai/v1",
        default_model: "llama-3.3-70b",
        api_key_env: "CEREBRAS_API_KEY",
        requires_api_key: true,
        local: false,
    },
    // --- China mainland cloud providers ---
    StaticPreset {
        id: "deepseek",
        display_name: "DeepSeek",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.deepseek.com/v1",
        default_model: "deepseek-chat",
        api_key_env: "DEEPSEEK_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "kimi",
        display_name: "Moonshot Kimi",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.moonshot.cn/v1",
        default_model: "moonshot-v1-auto",
        api_key_env: "MOONSHOT_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "qwen",
        display_name: "Alibaba Qwen (DashScope)",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "dashscope.aliyuncs.com/compatible-mode/v1",
        default_model: "qwen-plus",
        api_key_env: "DASHSCOPE_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "zhipu",
        display_name: "Zhipu GLM",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "open.bigmodel.cn/api/paas/v4",
        default_model: "glm-4-plus",
        api_key_env: "ZHIPU_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "minimax",
        display_name: "MiniMax",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.minimax.chat/v1",
        default_model: "MiniMax-Text-01",
        api_key_env: "MINIMAX_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "volcengine",
        display_name: "Volcengine Ark (Doubao)",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "ark.cn-beijing.volces.com/api/v3",
        default_model: "doubao-1-5-pro-32k",
        api_key_env: "ARK_API_KEY",
        requires_api_key: true,
        local: false,
    },
    StaticPreset {
        id: "siliconflow",
        display_name: "SiliconFlow",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "https",
        host_path: "api.siliconflow.cn/v1",
        default_model: "deepseek-ai/DeepSeek-V3",
        api_key_env: "SILICONFLOW_API_KEY",
        requires_api_key: true,
        local: false,
    },
    // --- Local / self-hosted runtimes ---
    StaticPreset {
        id: "ollama",
        display_name: "Ollama (Local)",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "http",
        host_path: "127.0.0.1:11434/v1",
        default_model: "qwen2.5:7b",
        api_key_env: "",
        requires_api_key: false,
        local: true,
    },
    StaticPreset {
        id: "lmstudio",
        display_name: "LM Studio (Local)",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "http",
        host_path: "127.0.0.1:1234/v1",
        default_model: "local-model",
        api_key_env: "",
        requires_api_key: false,
        local: true,
    },
    StaticPreset {
        id: "vllm",
        display_name: "vLLM (Self-Hosted)",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "http",
        host_path: "127.0.0.1:8000/v1",
        default_model: "default",
        api_key_env: "VLLM_API_KEY",
        requires_api_key: false,
        local: true,
    },
    StaticPreset {
        id: "llama_cpp",
        display_name: "llama.cpp Server (Local)",
        protocol: ProviderKind::OpenAiCompatible,
        scheme: "http",
        host_path: "127.0.0.1:8080/v1",
        default_model: "local-model",
        api_key_env: "",
        requires_api_key: false,
        local: true,
    },
];

impl StaticPreset {
    fn to_owned(&self) -> ProviderPreset {
        ProviderPreset {
            id: self.id.to_string(),
            display_name: self.display_name.to_string(),
            protocol: self.protocol,
            default_base_url: format!("{}://{}", self.scheme, self.host_path),
            default_model: self.default_model.to_string(),
            api_key_env: self.api_key_env.to_string(),
            requires_api_key: self.requires_api_key,
            local: self.local,
        }
    }
}

/// Return all 22 built-in declarative provider presets.
pub fn builtin_presets() -> Vec<ProviderPreset> {
    PRESETS.iter().map(StaticPreset::to_owned).collect()
}

/// Look up a preset by canonical id or common alias (case-insensitive).
pub fn find_preset(id_or_alias: &str) -> Option<ProviderPreset> {
    let norm = id_or_alias.trim().to_ascii_lowercase();
    let canonical = match norm.as_str() {
        "claude" => "anthropic",
        "google" | "google_gemini" | "google-gemini" => "gemini",
        "moonshot" => "kimi",
        "dashscope" | "alibaba" => "qwen",
        "glm" | "bigmodel" => "zhipu",
        "doubao" | "ark" => "volcengine",
        "grok" => "xai",
        "llama.cpp" | "llamacpp" => "llama_cpp",
        other => other,
    };
    PRESETS
        .iter()
        .find(|p| p.id == canonical)
        .map(StaticPreset::to_owned)
}

/// Build a `SessionConfig` directly from a preset id or alias.
pub fn session_config_from_preset(
    preset_id: &str,
    api_key: impl Into<String>,
    model_override: Option<String>,
    base_url_override: Option<String>,
    system_prompt: impl Into<String>,
) -> Result<SessionConfig, ErrorInfo> {
    let preset = find_preset(preset_id).ok_or_else(|| {
        ErrorInfo::new(
            ErrorCode::InvalidConfig,
            format!("unknown provider preset `{preset_id}`"),
        )
    })?;
    Ok(SessionConfig {
        provider: preset.protocol,
        base_url: base_url_override
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(preset.default_base_url),
        api_key: api_key.into(),
        model: model_override
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(preset.default_model),
        system_prompt: system_prompt.into(),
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_has_at_least_20_unique_presets() {
        let all = builtin_presets();
        assert!(all.len() >= 20, "expected >= 20 presets, got {}", all.len());
        let ids: HashSet<&str> = all.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids.len(), all.len(), "preset ids must be unique");
    }

    #[test]
    fn aliases_and_session_config_builder_resolve_protocols() {
        let claude = session_config_from_preset("claude", "sk-ant", None, None, "Hi").unwrap();
        assert_eq!(claude.provider, ProviderKind::AnthropicMessages);
        assert_eq!(claude.base_url, "https://api.anthropic.com/v1");

        let gemini = session_config_from_preset(
            "google",
            "AIza-test",
            Some("gemini-2.5-pro".into()),
            None,
            "Hi",
        )
        .unwrap();
        assert_eq!(gemini.provider, ProviderKind::GeminiNative);
        assert_eq!(gemini.model, "gemini-2.5-pro");

        let kimi = find_preset("moonshot").unwrap();
        assert_eq!(kimi.id, "kimi");
        assert_eq!(kimi.protocol, ProviderKind::OpenAiCompatible);

        let ollama = find_preset("ollama").unwrap();
        assert!(ollama.local);
        assert!(!ollama.requires_api_key);
    }
}
