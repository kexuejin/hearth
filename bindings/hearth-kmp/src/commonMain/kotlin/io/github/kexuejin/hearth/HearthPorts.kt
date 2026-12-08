package io.github.kexuejin.hearth

/**
 * Low-level synchronous engine port backed by UniFFI (`HearthSession`) in production
 * or a pure-Kotlin fake in unit tests. Mirrors `luciola-kmp`'s `DiscoveryEnginePort`.
 */
interface HearthEnginePort {
    fun pushUserMessage(text: String)
    fun pushUserPartsJson(partsJson: String)
    fun stepJson(): String
    fun feedSseBytes(reqId: String, bytes: ByteArray): String
    fun finishHttp(reqId: String, status: Int, transportError: String?)
    fun submitApproval(callId: String, approved: Boolean, reason: String?)
    fun submitToolResult(callId: String, outputJson: String, isError: Boolean)
    fun submitUserAnswer(questionId: String, answer: String): Boolean
    fun steer(message: String)
    fun followup(message: String)
    fun popFollowup(): String?
    fun registerSkillMarkdown(markdown: String): String?
    fun applyCompaction(summary: String, keepRecentTurns: Int? = null): Int
    fun applyCompactionFromSse(sseBytes: ByteArray, keepRecentTurns: Int? = null): Int
    fun setMode(mode: SessionMode)
    fun cancel()
    fun snapshotJson(): String
}

data class HttpStreamResult(
    val statusCode: Int,
    val transportError: String? = null,
)

/**
 * Platform-native streaming HTTP port:
 * - Android: OkHttp
 * - Tenon KMP: Ktor
 * - iOS: NSURLSession
 */
interface HttpStreamPort {
    suspend fun stream(
        request: HttpRequestSpec,
        onChunk: (ByteArray) -> Unit,
    ): HttpStreamResult
}

data class ToolExecutionResult(
    val outputJson: String,
    val isError: Boolean = false,
)

/** Host-provided local tool dispatcher (database queries, clipboard, device actions). */
interface ToolExecutorPort {
    suspend fun execute(call: ToolCallRequest): ToolExecutionResult
}

data class ApprovalDecision(
    val approved: Boolean,
    val reason: String? = null,
)

/** Host UI port for high-risk tool approvals and `ask_user` prompts. */
interface InteractionPort {
    suspend fun requestApproval(request: ApprovalRequest): ApprovalDecision
    suspend fun askUser(question: UserQuestionRequest): String
}

/** Optional custom context summarizer; return null to fall back to `HttpStreamPort` + `summaryRequest`. */
interface CompactionPort {
    suspend fun summarize(action: NextAction.CompactContext): String?
}

/** Optional snapshot store (e.g. SQLDelight on Tenon, Room/SharedPreferences on Android). */
interface SessionStorePort {
    suspend fun saveSnapshot(sessionId: String, snapshotJson: String)
    suspend fun loadSnapshot(sessionId: String): String?
}
