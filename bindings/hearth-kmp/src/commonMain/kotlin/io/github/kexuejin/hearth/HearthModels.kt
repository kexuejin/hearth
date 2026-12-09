package io.github.kexuejin.hearth

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement

/** Shared lenient JSON codec matching `hearth-proto` wire serialization. */
val HearthJson: Json = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
    explicitNulls = false
}

@Serializable
enum class SessionMode {
    @SerialName("normal") NORMAL,
    @SerialName("plan") PLAN,
}

@Serializable
enum class RiskLevel {
    @SerialName("read_only") READ_ONLY,
    @SerialName("write") WRITE,
    @SerialName("high") HIGH,
}

@Serializable
enum class SessionPhase {
    @SerialName("idle") IDLE,
    @SerialName("awaiting_model") AWAITING_MODEL,
    @SerialName("streaming_model") STREAMING_MODEL,
    @SerialName("awaiting_approval") AWAITING_APPROVAL,
    @SerialName("awaiting_tools") AWAITING_TOOLS,
    @SerialName("awaiting_user_question") AWAITING_USER_QUESTION,
    @SerialName("compacting") COMPACTING,
    @SerialName("done") DONE,
    @SerialName("cancelled") CANCELLED,
    @SerialName("failed") FAILED,
}

@Serializable
data class ToolSpec(
    val name: String,
    val description: String,
    @SerialName("input_schema") val inputSchema: JsonElement,
    val risk: RiskLevel = RiskLevel.READ_ONLY,
)

@Serializable
enum class ReasoningEffort {
    @SerialName("low") LOW,
    @SerialName("medium") MEDIUM,
    @SerialName("high") HIGH,
}

@Serializable
sealed class ResponseFormat {
    @Serializable
    @SerialName("text")
    data object Text : ResponseFormat()

    @Serializable
    @SerialName("json_object")
    data object JsonObject : ResponseFormat()

    @Serializable
    @SerialName("json_schema")
    data class JsonSchema(
        val name: String,
        val schema: JsonElement,
        val strict: Boolean = true,
    ) : ResponseFormat()
}

@Serializable
enum class PermissionEffect {
    @SerialName("allow") ALLOW,
    @SerialName("ask") ASK,
    @SerialName("deny") DENY,
}

@Serializable
data class PermissionRule(
    val tool: String,
    @SerialName("arg_key") val argKey: String? = null,
    @SerialName("arg_prefix") val argPrefix: String? = null,
    val effect: PermissionEffect,
    val reason: String? = null,
)

@Serializable
data class FallbackProfile(
    val provider: String = "open_ai_compatible",
    @SerialName("base_url") val baseUrl: String,
    @SerialName("api_key") val apiKey: String,
    val model: String,
    @SerialName("extra_headers") val extraHeaders: List<List<String>> = emptyList(),
)

@Serializable
data class CheckpointSummary(
    val id: String,
    val label: String? = null,
    @SerialName("turn_id") val turnId: Long,
    @SerialName("message_count") val messageCount: Int,
)

@Serializable
data class SessionMetrics(
    @SerialName("active_model") val activeModel: String,
    @SerialName("turns_completed") val turnsCompleted: Long,
    @SerialName("tool_calls_total") val toolCallsTotal: Long,
    @SerialName("tool_errors_total") val toolErrorsTotal: Long,
    @SerialName("compactions_total") val compactionsTotal: Long,
    @SerialName("fallbacks_total") val fallbacksTotal: Long,
    val usage: TokenUsage,
    @SerialName("estimated_cost_usd") val estimatedCostUsd: Double,
)

@Serializable
data class SubagentSpec(
    val role: String,
    @SerialName("system_prompt") val systemPrompt: String,
    val provider: String? = null,
    @SerialName("base_url") val baseUrl: String? = null,
    @SerialName("api_key") val apiKey: String? = null,
    val model: String? = null,
    @SerialName("allowed_tools") val allowedTools: List<String>? = null,
    @SerialName("max_turns") val maxTurns: Int? = null,
    @SerialName("max_cost_usd") val maxCostUsd: Double? = null,
    val mode: SessionMode? = null,
)

@Serializable
data class SessionConfig(
    val provider: String = "open_ai_compatible",
    @SerialName("base_url") val baseUrl: String,
    @SerialName("api_key") val apiKey: String,
    val model: String,
    @SerialName("system_prompt") val systemPrompt: String,
    @SerialName("max_turns") val maxTurns: Int = 12,
    @SerialName("max_total_tokens") val maxTotalTokens: Long = 200_000,
    @SerialName("max_output_tokens") val maxOutputTokens: Int = 8_192,
    @SerialName("context_window") val contextWindow: Long = 128_000,
    @SerialName("compaction_threshold_percent") val compactionThresholdPercent: Int = 80,
    @SerialName("compaction_keep_recent_turns") val compactionKeepRecentTurns: Int = 2,
    @SerialName("max_compactions_per_turn") val maxCompactionsPerTurn: Int = 2,
    val mode: SessionMode = SessionMode.NORMAL,
    @SerialName("max_tool_output_bytes") val maxToolOutputBytes: Int = 32 * 1024,
    @SerialName("enable_prompt_caching") val enablePromptCaching: Boolean = false,
    val temperature: Float? = null,
    @SerialName("top_p") val topP: Float? = null,
    @SerialName("reasoning_effort") val reasoningEffort: ReasoningEffort? = null,
    @SerialName("thinking_budget_tokens") val thinkingBudgetTokens: Int? = null,
    @SerialName("response_format") val responseFormat: ResponseFormat? = null,
    @SerialName("fallback_profiles") val fallbackProfiles: List<FallbackProfile> = emptyList(),
    @SerialName("permission_rules") val permissionRules: List<PermissionRule> = emptyList(),
    @SerialName("max_cost_usd") val maxCostUsd: Double? = null,
    @SerialName("extra_headers") val extraHeaders: List<List<String>> = emptyList(),
    val tools: List<ToolSpec> = emptyList(),
)

/** Exponential backoff retry settings for `AgentController` on HTTP 429 / 5xx responses. */
data class RetryConfig(
    val maxRetries: Int = 3,
    val initialBackoffMs: Long = 200L,
    val maxBackoffMs: Long = 5_000L,
)

/** Multimodal user turn part (`text` or inline base64 image). */
@Serializable
sealed class UserPart {
    @Serializable
    @SerialName("text")
    data class Text(val text: String) : UserPart()

    @Serializable
    @SerialName("image_base64")
    data class ImageBase64(
        @SerialName("media_type") val mediaType: String,
        val data: String,
    ) : UserPart()
}

@Serializable
data class HttpRequestSpec(
    @SerialName("req_id") val reqId: String,
    val method: String,
    val url: String,
    val headers: List<List<String>>,
    val body: String,
)

@Serializable
data class ToolCallRequest(
    @SerialName("call_id") val callId: String,
    val name: String,
    val arguments: JsonElement,
    val risk: RiskLevel = RiskLevel.READ_ONLY,
)

@Serializable
data class ApprovalRequest(
    @SerialName("call_id") val callId: String,
    val name: String,
    val risk: RiskLevel,
    val arguments: JsonElement,
    val summary: String,
)

@Serializable
data class UserQuestionRequest(
    val id: String,
    @SerialName("call_id") val callId: String,
    val prompt: String,
    val options: List<String> = emptyList(),
)

@Serializable
data class TokenUsage(
    @SerialName("prompt_tokens") val promptTokens: Long = 0,
    @SerialName("completion_tokens") val completionTokens: Long = 0,
    @SerialName("total_tokens") val totalTokens: Long = 0,
    @SerialName("cache_read_tokens") val cacheReadTokens: Long = 0,
    @SerialName("cache_creation_tokens") val cacheCreationTokens: Long = 0,
)

@Serializable
data class ErrorInfo(
    val code: String,
    val message: String,
    val retryable: Boolean = false,
)

@Serializable
sealed class NextAction {
    @Serializable
    @SerialName("idle")
    data object Idle : NextAction()

    @Serializable
    @SerialName("send_http")
    data class SendHttp(val request: HttpRequestSpec) : NextAction()

    @Serializable
    @SerialName("run_tools")
    data class RunTools(val calls: List<ToolCallRequest>) : NextAction()

    @Serializable
    @SerialName("wait_approval")
    data class WaitApproval(val requests: List<ApprovalRequest>) : NextAction()

    @Serializable
    @SerialName("wait_user_question")
    data class WaitUserQuestion(val question: UserQuestionRequest) : NextAction()

    @Serializable
    @SerialName("compact_context")
    data class CompactContext(
        val reason: String,
        @SerialName("target_tokens") val targetTokens: Long,
        @SerialName("estimated_tokens") val estimatedTokens: Long = 0,
        @SerialName("keep_recent_turns") val keepRecentTurns: Int = 2,
        @SerialName("summary_request") val summaryRequest: HttpRequestSpec? = null,
    ) : NextAction()

    @Serializable
    @SerialName("done")
    data class Done(
        @SerialName("final_text") val finalText: String,
        val usage: TokenUsage,
    ) : NextAction()

    @Serializable
    @SerialName("failed")
    data class Failed(val error: ErrorInfo) : NextAction()
}

/** Untyped envelope for `SessionEvent` (`{"type":"...","data":{...}}`), ready for UI routing. */
@Serializable
data class SessionEventEnvelope(
    val type: String,
    val data: JsonElement? = null,
)

@Serializable
data class StepOutput(
    val action: NextAction,
    val events: List<SessionEventEnvelope> = emptyList(),
)
