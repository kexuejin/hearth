package io.github.kexuejin.hearth

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

data class AgentUiState(
    val phase: SessionPhase = SessionPhase.IDLE,
    val streamingText: String = "",
    val usage: TokenUsage = TokenUsage(),
    val lastError: ErrorInfo? = null,
    val pendingApprovals: List<ApprovalRequest> = emptyList(),
    val pendingQuestion: UserQuestionRequest? = null,
)

sealed class TurnOutcome {
    data class Done(val finalText: String, val usage: TokenUsage) : TurnOutcome()
    data class Failed(val error: ErrorInfo) : TurnOutcome()
}

/**
 * Cross-platform `commonMain` controller driving a zero-IO `HearthEnginePort`
 * through host-injected HTTP, Tool, Interaction, Compaction, and Snapshot ports.
 *
 * Features:
 * - Automatic snapshot checkpointing before suspending on `WaitApproval` or `WaitUserQuestion`.
 * - Exponential backoff retry on HTTP 429 / 5xx (prior to receiving any SSE chunk).
 * - Cooperative coroutine cancellation (propagates `engine.cancel()` on `CancellationException`).
 * - Optional concurrent execution of all-`ReadOnly` tool batches (`parallelReadOnlyTools`).
 */
class AgentController(
    private val sessionId: String,
    private val engine: HearthEnginePort,
    private val http: HttpStreamPort,
    private val tools: ToolExecutorPort,
    private val interaction: InteractionPort,
    private val store: SessionStorePort? = null,
    private val compaction: CompactionPort? = null,
    private val retryConfig: RetryConfig = RetryConfig(),
    private val parallelReadOnlyTools: Boolean = false,
) {
    private val _uiState = MutableStateFlow(AgentUiState())
    val uiState: StateFlow<AgentUiState> = _uiState.asStateFlow()

    private val _events = MutableSharedFlow<SessionEventEnvelope>(extraBufferCapacity = 64)
    val events: SharedFlow<SessionEventEnvelope> = _events.asSharedFlow()

    fun registerSkillMarkdown(markdown: String): String? = engine.registerSkillMarkdown(markdown)

    fun setMode(mode: SessionMode) = engine.setMode(mode)

    fun steer(message: String) = engine.steer(message)

    fun followup(message: String) = engine.followup(message)

    fun popFollowup(): String? = engine.popFollowup()

    fun cancel() {
        engine.cancel()
        _uiState.update {
            it.copy(
                phase = SessionPhase.CANCELLED,
                pendingApprovals = emptyList(),
                pendingQuestion = null,
            )
        }
    }

    suspend fun checkpoint() {
        store?.saveSnapshot(sessionId, engine.snapshotJson())
    }

    suspend fun runTurn(userMessage: String): TurnOutcome {
        _uiState.update { it.copy(streamingText = "", lastError = null) }
        engine.pushUserMessage(userMessage)
        return driveUntilTerminal()
    }

    /** Run a multimodal user turn (`UserPart.Text` / `UserPart.ImageBase64`). */
    suspend fun runTurn(parts: List<UserPart>): TurnOutcome {
        _uiState.update { it.copy(streamingText = "", lastError = null) }
        val encoded = HearthJson.encodeToString(ListSerializer(UserPart.serializer()), parts)
        engine.pushUserPartsJson(encoded)
        return driveUntilTerminal()
    }

    /** Resume a previously suspended turn after restoring `engine` from a saved snapshot. */
    suspend fun resumeTurn(): TurnOutcome = driveUntilTerminal()

    private suspend fun driveUntilTerminal(): TurnOutcome {
        try {
            while (true) {
                val step = HearthJson.decodeFromString(StepOutput.serializer(), engine.stepJson())
                dispatchEvents(step.events)

                when (val action = step.action) {
                    is NextAction.Idle -> {
                        _uiState.update { it.copy(phase = SessionPhase.IDLE) }
                        return TurnOutcome.Done("", _uiState.value.usage)
                    }

                    is NextAction.SendHttp -> {
                        _uiState.update { it.copy(phase = SessionPhase.STREAMING_MODEL) }
                        executeHttpWithRetry(action.request)
                    }

                    is NextAction.RunTools -> {
                        _uiState.update { it.copy(phase = SessionPhase.AWAITING_TOOLS) }
                        val runParallel = parallelReadOnlyTools &&
                            action.calls.size > 1 &&
                            action.calls.all { it.risk == RiskLevel.READ_ONLY }
                        if (runParallel) {
                            val results = coroutineScope {
                                action.calls.map { call -> async { call to tools.execute(call) } }.awaitAll()
                            }
                            for ((call, result) in results) {
                                engine.submitToolResult(call.callId, result.outputJson, result.isError)
                            }
                        } else {
                            for (call in action.calls) {
                                val result = tools.execute(call)
                                engine.submitToolResult(call.callId, result.outputJson, result.isError)
                            }
                        }
                    }

                    is NextAction.WaitApproval -> {
                        _uiState.update {
                            it.copy(
                                phase = SessionPhase.AWAITING_APPROVAL,
                                pendingApprovals = action.requests,
                            )
                        }
                        checkpoint()
                        for (req in action.requests) {
                            val decision = interaction.requestApproval(req)
                            engine.submitApproval(req.callId, decision.approved, decision.reason)
                        }
                        _uiState.update { it.copy(pendingApprovals = emptyList()) }
                    }

                    is NextAction.WaitUserQuestion -> {
                        _uiState.update {
                            it.copy(
                                phase = SessionPhase.AWAITING_USER_QUESTION,
                                pendingQuestion = action.question,
                            )
                        }
                        checkpoint()
                        val answer = interaction.askUser(action.question)
                        engine.submitUserAnswer(action.question.id, answer)
                        _uiState.update { it.copy(pendingQuestion = null) }
                    }

                    is NextAction.CompactContext -> {
                        _uiState.update { it.copy(phase = SessionPhase.COMPACTING) }
                        val customSummary = compaction?.summarize(action)
                        if (!customSummary.isNullOrBlank()) {
                            engine.applyCompaction(customSummary, action.keepRecentTurns)
                        } else if (action.summaryRequest != null) {
                            val chunks = mutableListOf<ByteArray>()
                            var totalSize = 0
                            val res = http.stream(action.summaryRequest) { chunk ->
                                chunks += chunk
                                totalSize += chunk.size
                            }
                            if (res.statusCode in 200..299 && res.transportError == null && totalSize > 0) {
                                val merged = ByteArray(totalSize)
                                var pos = 0
                                for (c in chunks) {
                                    c.copyInto(merged, pos)
                                    pos += c.size
                                }
                                engine.applyCompactionFromSse(merged, action.keepRecentTurns)
                            } else {
                                engine.applyCompaction("", action.keepRecentTurns)
                            }
                        } else {
                            engine.applyCompaction("", action.keepRecentTurns)
                        }
                    }

                    is NextAction.Done -> {
                        _uiState.update {
                            it.copy(
                                phase = SessionPhase.DONE,
                                streamingText = action.finalText,
                                usage = action.usage,
                            )
                        }
                        checkpoint()
                        return TurnOutcome.Done(action.finalText, action.usage)
                    }

                    is NextAction.Failed -> {
                        _uiState.update {
                            it.copy(
                                phase = SessionPhase.FAILED,
                                lastError = action.error,
                            )
                        }
                        return TurnOutcome.Failed(action.error)
                    }
                }
            }
        } catch (ce: CancellationException) {
            cancel()
            throw ce
        }
    }

    private suspend fun executeHttpWithRetry(request: HttpRequestSpec) {
        val maxAttempts = retryConfig.maxRetries.coerceAtLeast(0)
        for (attempt in 0..maxAttempts) {
            var sawChunk = false
            val res = http.stream(request) { chunk ->
                sawChunk = true
                val rawEvents = engine.feedSseBytes(request.reqId, chunk)
                val decoded = HearthJson.decodeFromString(
                    ListSerializer(SessionEventEnvelope.serializer()),
                    rawEvents,
                )
                dispatchEvents(decoded)
            }
            val retryableStatus = res.statusCode == 429 || res.statusCode in 500..599
            if (!sawChunk && retryableStatus && attempt < maxAttempts) {
                val shift = attempt.coerceAtMost(10)
                val backoffMs = (retryConfig.initialBackoffMs shl shift)
                    .coerceAtMost(retryConfig.maxBackoffMs)
                    .coerceAtLeast(0L)
                if (backoffMs > 0L) {
                    delay(backoffMs)
                }
                continue
            }
            engine.finishHttp(request.reqId, res.statusCode, res.transportError)
            return
        }
    }

    private fun dispatchEvents(list: List<SessionEventEnvelope>) {
        for (ev in list) {
            _events.tryEmit(ev)
            if (ev.type == "assistant_delta") {
                val delta = ev.data?.jsonObject?.get("delta")?.jsonPrimitive?.content.orEmpty()
                if (delta.isNotEmpty()) {
                    _uiState.update { it.copy(streamingText = it.streamingText + delta) }
                }
            }
        }
    }
}
