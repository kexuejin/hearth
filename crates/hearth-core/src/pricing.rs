//! Built-in model pricing table and zero-IO session telemetry metrics.

use hearth_proto::TokenUsage;
use serde::{Deserialize, Serialize};

/// Per-million-token USD rates for a model family.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct ModelPricing {
    pub input_per_million: f64,
    pub output_per_million: f64,
    pub cache_read_per_million: f64,
    pub cache_write_per_million: f64,
}

impl ModelPricing {
    /// Compute estimated USD cost for a single `TokenUsage` delta or cumulative total.
    ///
    /// Cache read/creation tokens are priced at their dedicated rates; remaining prompt tokens
    /// are billed at `input_per_million`.
    pub fn estimate_cost_usd(self, usage: TokenUsage) -> f64 {
        let cached_total = usage
            .cache_read_tokens
            .saturating_add(usage.cache_creation_tokens);
        let uncached_input = usage.prompt_tokens.saturating_sub(cached_total);
        (uncached_input as f64 * self.input_per_million
            + usage.cache_read_tokens as f64 * self.cache_read_per_million
            + usage.cache_creation_tokens as f64 * self.cache_write_per_million
            + usage.completion_tokens as f64 * self.output_per_million)
            / 1_000_000.0
    }
}

/// Look up built-in reference USD pricing by model identifier (handles provider prefixes such as
/// `openai/gpt-4o` or `anthropic/claude-sonnet-4-20250514`). Returns `None` for local/unknown models.
pub fn lookup_model_pricing(model: &str) -> Option<ModelPricing> {
    let normalized = model
        .trim()
        .to_ascii_lowercase();
    let base = normalized.rsplit('/').next().unwrap_or(&normalized);

    // Anthropic Claude
    if base.starts_with("claude-opus-4") || base.starts_with("claude-3-opus") {
        return Some(ModelPricing {
            input_per_million: 15.0,
            output_per_million: 75.0,
            cache_read_per_million: 1.5,
            cache_write_per_million: 18.75,
        });
    }
    if base.starts_with("claude-sonnet-4")
        || base.starts_with("claude-3-7-sonnet")
        || base.starts_with("claude-3-5-sonnet")
    {
        return Some(ModelPricing {
            input_per_million: 3.0,
            output_per_million: 15.0,
            cache_read_per_million: 0.30,
            cache_write_per_million: 3.75,
        });
    }
    if base.starts_with("claude-3-5-haiku") || base.starts_with("claude-haiku") {
        return Some(ModelPricing {
            input_per_million: 0.80,
            output_per_million: 4.0,
            cache_read_per_million: 0.08,
            cache_write_per_million: 1.0,
        });
    }

    // OpenAI
    if base.starts_with("gpt-4o-mini") || base.starts_with("gpt-4.1-mini") {
        return Some(ModelPricing {
            input_per_million: 0.15,
            output_per_million: 0.60,
            cache_read_per_million: 0.075,
            cache_write_per_million: 0.15,
        });
    }
    if base.starts_with("gpt-4o") || base.starts_with("gpt-4.1") {
        return Some(ModelPricing {
            input_per_million: 2.50,
            output_per_million: 10.0,
            cache_read_per_million: 1.25,
            cache_write_per_million: 2.50,
        });
    }
    if base.starts_with("o3-mini") || base.starts_with("o4-mini") {
        return Some(ModelPricing {
            input_per_million: 1.10,
            output_per_million: 4.40,
            cache_read_per_million: 0.55,
            cache_write_per_million: 1.10,
        });
    }
    if base.starts_with("gpt-5") {
        return Some(ModelPricing {
            input_per_million: 1.25,
            output_per_million: 10.0,
            cache_read_per_million: 0.125,
            cache_write_per_million: 1.25,
        });
    }

    // Google Gemini
    if base.starts_with("gemini-2.5-pro") {
        return Some(ModelPricing {
            input_per_million: 1.25,
            output_per_million: 10.0,
            cache_read_per_million: 0.3125,
            cache_write_per_million: 1.25,
        });
    }
    if base.starts_with("gemini-2.5-flash") || base.starts_with("gemini-2.0-flash") {
        return Some(ModelPricing {
            input_per_million: 0.15,
            output_per_million: 0.60,
            cache_read_per_million: 0.0375,
            cache_write_per_million: 0.15,
        });
    }

    // DeepSeek
    if base.starts_with("deepseek-reasoner") || base.starts_with("deepseek-r1") {
        return Some(ModelPricing {
            input_per_million: 0.55,
            output_per_million: 2.19,
            cache_read_per_million: 0.14,
            cache_write_per_million: 0.55,
        });
    }
    if base.starts_with("deepseek-chat") || base.starts_with("deepseek-v3") {
        return Some(ModelPricing {
            input_per_million: 0.27,
            output_per_million: 1.10,
            cache_read_per_million: 0.07,
            cache_write_per_million: 0.27,
        });
    }

    // Qwen
    if base.starts_with("qwen-max") || base.starts_with("qwen3-max") {
        return Some(ModelPricing {
            input_per_million: 1.60,
            output_per_million: 6.40,
            cache_read_per_million: 0.40,
            cache_write_per_million: 1.60,
        });
    }
    if base.starts_with("qwen-plus") || base.starts_with("qwen3-plus") {
        return Some(ModelPricing {
            input_per_million: 0.40,
            output_per_million: 1.20,
            cache_read_per_million: 0.10,
            cache_write_per_million: 0.40,
        });
    }

    None
}

/// Estimate USD cost for `usage` on `model` using the built-in reference pricing table.
pub fn estimate_cost_usd(model: &str, usage: TokenUsage) -> Option<f64> {
    lookup_model_pricing(model).map(|p| p.estimate_cost_usd(usage))
}

/// Structured observability snapshot returned by `AgentSession::metrics()`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionMetrics {
    pub active_model: String,
    pub turns_completed: u64,
    pub tool_calls_total: u64,
    pub tool_errors_total: u64,
    pub compactions_total: u64,
    pub fallbacks_total: u64,
    pub usage: TokenUsage,
    pub estimated_cost_usd: f64,
}
