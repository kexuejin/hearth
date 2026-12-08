package io.github.kexuejin.hearth

import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

class AgentControllerJnaTest {

    private fun testConfig(): SessionConfig = SessionConfig(
        baseUrl = "https://api.example.invalid/v1",
        apiKey = "sk-test",
        model = "gpt-test",
        systemPrompt = "You are Hearth.",
        maxTurns = 6,
        maxTotalTokens = 50_000,
        tools = listOf(
            ToolSpec(
                name = "write_note",
                description = "Write a local note",
                inputSchema = buildJsonObject {
                    put("type", "object")
                    putJsonObject("properties") {
                        putJsonObject("text") { put("type", "string") }
                    }
                    putJsonArray("required") { add(JsonPrimitive("text")) }
                },
                risk = RiskLevel.WRITE,
            ),
        ),
    )

    private class ScriptedHttp(
        private val responses: ArrayDeque<String>,
        private val chunkBytes: Int = 9,
    ) : HttpStreamPort {
        val capturedRequests = mutableListOf<HttpRequestSpec>()

        override suspend fun stream(
            request: HttpRequestSpec,
            onChunk: (ByteArray) -> Unit,
        ): HttpStreamResult {
            capturedRequests += request
            val body = responses.removeFirst()
            val raw = body.encodeToByteArray()
            var offset = 0
            while (offset < raw.size) {
                val end = minOf(offset + chunkBytes, raw.size)
                onChunk(raw.copyOfRange(offset, end))
                offset = end
            }
            return HttpStreamResult(statusCode = 200)
        }
    }

    private class InMemoryStore : SessionStorePort {
        val snapshots = mutableMapOf<String, String>()
        override suspend fun saveSnapshot(sessionId: String, snapshotJson: String) {
            snapshots[sessionId] = snapshotJson
        }
        override suspend fun loadSnapshot(sessionId: String): String? = snapshots[sessionId]
    }

    private val noopTools = object : ToolExecutorPort {
        override suspend fun execute(call: ToolCallRequest) =
            ToolExecutionResult(outputJson = """{"ok":true,"tool":"${call.name}"}""")
    }

    private val autoInteract = object : InteractionPort {
        override suspend fun requestApproval(request: ApprovalRequest) = ApprovalDecision(approved = true)
        override suspend fun askUser(question: UserQuestionRequest) = "B"
    }

    @Test
    fun jnaStreamingTextHandlesUtf8ByteSplits() = runTest {
        val sse = buildString {
            append("""data: {"choices":[{"delta":{"content":"你"}}]}""" + "\n\n")
            append("""data: {"choices":[{"delta":{"content":"好，Hearth！"}}]}""" + "\n\n")
            append("""data: {"usage":{"prompt_tokens":12,"completion_tokens":6,"total_tokens":18},"choices":[{"delta":{},"finish_reason":"stop"}]}""" + "\n\n")
            append("data: [DONE]\n\n")
        }
        val engine = UniffiHearthEngineAdapter.fromConfig(testConfig())
        val controller = AgentController(
            sessionId = "s_stream",
            engine = engine,
            http = ScriptedHttp(ArrayDeque(listOf(sse)), chunkBytes = 7),
            tools = noopTools,
            interaction = autoInteract,
        )

        val outcome = controller.runTurn("打个招呼")
        assertTrue(outcome is TurnOutcome.Done)
        assertEquals("你好，Hearth！", outcome.finalText)
        assertEquals(18L, outcome.usage.totalTokens)
        assertEquals(SessionPhase.DONE, controller.uiState.value.phase)
    }

    @Test
    fun jnaWriteToolSuspendsCheckpointsSnapshotAndResumesInFreshEngine() = runTest {
        val toolSse = """
            data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_w1","type":"function","function":{"name":"write_note","arguments":"{\"text\":\"hello\"}"}}]},"finish_reason":"tool_calls"}]}

            data: [DONE]

        """.trimIndent() + "\n"
        val finalSse = """
            data: {"choices":[{"delta":{"content":"已保存 hello"},"finish_reason":"stop"}]}

            data: [DONE]

        """.trimIndent() + "\n"

        val store = InMemoryStore()
        val firstEngine = UniffiHearthEngineAdapter.fromConfig(testConfig())
        val crashingApproval = object : InteractionPort {
            override suspend fun requestApproval(request: ApprovalRequest): ApprovalDecision {
                throw IllegalStateException("simulated app kill before user clicked approve")
            }
            override suspend fun askUser(question: UserQuestionRequest) = ""
        }
        val firstController = AgentController(
            sessionId = "s_recover",
            engine = firstEngine,
            http = ScriptedHttp(ArrayDeque(listOf(toolSse))),
            tools = noopTools,
            interaction = crashingApproval,
            store = store,
        )
        runCatching { firstController.runTurn("写一条笔记") }

        val savedSnapshot = store.loadSnapshot("s_recover")
        assertNotNull(savedSnapshot, "snapshot must be checkpointed before suspending on approval")

        val restoredEngine = UniffiHearthEngineAdapter.fromSnapshot(savedSnapshot)
        var executedCall: ToolCallRequest? = null
        val trackingTools = object : ToolExecutorPort {
            override suspend fun execute(call: ToolCallRequest): ToolExecutionResult {
                executedCall = call
                return ToolExecutionResult("""{"saved":true}""")
            }
        }
        val secondController = AgentController(
            sessionId = "s_recover",
            engine = restoredEngine,
            http = ScriptedHttp(ArrayDeque(listOf(finalSse))),
            tools = trackingTools,
            interaction = autoInteract,
            store = store,
        )

        val outcome = secondController.resumeTurn()
        assertTrue(outcome is TurnOutcome.Done)
        assertEquals("已保存 hello", outcome.finalText)
        assertEquals("write_note", executedCall?.name)
    }

    @Test
    fun jnaAskUserAndSkillProgressiveDisclosureWorkEndToEnd() = runTest {
        val askSse = """
            data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_q","type":"function","function":{"name":"ask_user","arguments":"{\"prompt\":\"选哪个?\",\"options\":[\"A\",\"B\"]}"}}]},"finish_reason":"tool_calls"}]}

            data: [DONE]

        """.trimIndent() + "\n"
        val skillSse = """
            data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_sk","type":"function","function":{"name":"skill","arguments":"{\"name\":\"release\"}"}}]},"finish_reason":"tool_calls"}]}

            data: [DONE]

        """.trimIndent() + "\n"
        val doneSse = """
            data: {"choices":[{"delta":{"content":"已按方案 B 与 release 指南完成"},"finish_reason":"stop"}]}

            data: [DONE]

        """.trimIndent() + "\n"

        val http = ScriptedHttp(ArrayDeque(listOf(askSse, skillSse, doneSse)))
        val engine = UniffiHearthEngineAdapter.fromConfig(testConfig())
        val controller = AgentController(
            sessionId = "s_skill_ask",
            engine = engine,
            http = http,
            tools = noopTools,
            interaction = autoInteract,
        )
        assertEquals(
            "release",
            controller.registerSkillMarkdown(
                "---\nname: release\ndescription: Ship guide\n---\n# Release Steps\n1. Verify\n",
            ),
        )

        val outcome = controller.runTurn("帮我发布")
        assertTrue(outcome is TurnOutcome.Done)
        assertEquals("已按方案 B 与 release 指南完成", outcome.finalText)
        assertTrue(http.capturedRequests[0].body.contains("<available_skills>"))
        assertTrue(http.capturedRequests[2].body.contains("# Release Steps"))
    }

    @Test
    fun jnaAutoCompactionHandles80PercentThresholdAndHttp400Overflow() = runTest {
        val turn1Sse = """
            data: {"choices":[{"delta":{"content":"第一轮完成"},"finish_reason":"stop"}]}

            data: [DONE]

        """.trimIndent() + "\n"
        val summarySse = """
            data: {"choices":[{"delta":{"content":"第一轮核心摘要"},"finish_reason":"stop"}]}

            data: [DONE]

        """.trimIndent() + "\n"
        val turn2Sse = """
            data: {"choices":[{"delta":{"content":"压缩后继续完成"},"finish_reason":"stop"}]}

            data: [DONE]

        """.trimIndent() + "\n"

        // Case 1: 80% context_window threshold triggers proactive CompactContext via HttpStreamPort.
        val cfg80 = testConfig().copy(
            contextWindow = 100,
            compactionThresholdPercent = 80,
            compactionKeepRecentTurns = 1,
        )
        val http80 = ScriptedHttp(ArrayDeque(listOf(turn1Sse, summarySse, turn2Sse)))
        val controller80 = AgentController(
            sessionId = "s_compact_80",
            engine = UniffiHearthEngineAdapter.fromConfig(cfg80),
            http = http80,
            tools = noopTools,
            interaction = autoInteract,
        )
        val r1 = controller80.runTurn("A".repeat(160))
        assertTrue(r1 is TurnOutcome.Done)
        val r2 = controller80.runTurn("B".repeat(200))
        assertTrue(r2 is TurnOutcome.Done)
        assertEquals("压缩后继续完成", r2.finalText)
        assertEquals(3, http80.capturedRequests.size)
        assertTrue(http80.capturedRequests[1].reqId.startsWith("compact_"))
        assertTrue(http80.capturedRequests[2].body.contains("第一轮核心摘要"))

        // Case 2: HTTP 400 context_length_exceeded triggers compaction + automatic retry.
        val captured400 = mutableListOf<HttpRequestSpec>()
        var callIndex = 0
        val http400 = object : HttpStreamPort {
            override suspend fun stream(
                request: HttpRequestSpec,
                onChunk: (ByteArray) -> Unit,
            ): HttpStreamResult {
                captured400 += request
                return when (callIndex++) {
                    0 -> {
                        onChunk(turn1Sse.encodeToByteArray())
                        HttpStreamResult(statusCode = 200)
                    }
                    1 -> HttpStreamResult(
                        statusCode = 400,
                        transportError = """HTTP 400: {"error":{"code":"context_length_exceeded"}}""",
                    )
                    2 -> {
                        onChunk(summarySse.encodeToByteArray())
                        HttpStreamResult(statusCode = 200)
                    }
                    else -> {
                        onChunk(turn2Sse.encodeToByteArray())
                        HttpStreamResult(statusCode = 200)
                    }
                }
            }
        }
        val controller400 = AgentController(
            sessionId = "s_compact_400",
            engine = UniffiHearthEngineAdapter.fromConfig(testConfig().copy(compactionKeepRecentTurns = 1)),
            http = http400,
            tools = noopTools,
            interaction = autoInteract,
        )
        assertTrue(controller400.runTurn("第一轮对话") is TurnOutcome.Done)
        val recovered = controller400.runTurn("第二轮触发 400")
        assertTrue(recovered is TurnOutcome.Done)
        assertEquals("压缩后继续完成", recovered.finalText)
        assertEquals(4, captured400.size)
        assertTrue(captured400[3].body.contains("第一轮核心摘要"))
    }

    @Test
    fun jnaMultimodalUserPartsEncodeImagePayload() = runTest {
        val sse = """
            data: {"choices":[{"delta":{"content":"看到一张 PNG 图"},"finish_reason":"stop"}]}

            data: [DONE]

        """.trimIndent() + "\n"
        val http = ScriptedHttp(ArrayDeque(listOf(sse)))
        val controller = AgentController(
            sessionId = "s_mm",
            engine = UniffiHearthEngineAdapter.fromConfig(testConfig()),
            http = http,
            tools = noopTools,
            interaction = autoInteract,
        )
        val outcome = controller.runTurn(
            listOf(
                UserPart.Text("图里有什么?"),
                UserPart.ImageBase64(mediaType = "image/png", data = "iVBORw0KGgo="),
            ),
        )
        assertTrue(outcome is TurnOutcome.Done)
        assertEquals("看到一张 PNG 图", outcome.finalText)
        assertTrue(http.capturedRequests[0].body.contains("data:image/png;base64,iVBORw0KGgo="))
    }

    @Test
    fun jnaPlanModeBlocksWriteToolsAndHttpRetries429And503() = runTest {
        val toolSse = """
            data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c_w","type":"function","function":{"name":"write_note","arguments":"{\"text\":\"blocked\"}"}}]},"finish_reason":"tool_calls"}]}

            data: [DONE]

        """.trimIndent() + "\n"
        val doneSse = """
            data: {"choices":[{"delta":{"content":"已先输出计划"},"finish_reason":"stop"}]}

            data: [DONE]

        """.trimIndent() + "\n"

        var attempt = 0
        val retryHttp = object : HttpStreamPort {
            val requests = mutableListOf<HttpRequestSpec>()
            override suspend fun stream(
                request: HttpRequestSpec,
                onChunk: (ByteArray) -> Unit,
            ): HttpStreamResult {
                requests += request
                return when (attempt++) {
                    0 -> HttpStreamResult(statusCode = 429, transportError = "rate limited")
                    1 -> HttpStreamResult(statusCode = 503, transportError = "busy")
                    2 -> {
                        onChunk(toolSse.encodeToByteArray())
                        HttpStreamResult(statusCode = 200)
                    }
                    else -> {
                        onChunk(doneSse.encodeToByteArray())
                        HttpStreamResult(statusCode = 200)
                    }
                }
            }
        }

        var toolExecuted = false
        val trackingTools = object : ToolExecutorPort {
            override suspend fun execute(call: ToolCallRequest): ToolExecutionResult {
                toolExecuted = true
                return ToolExecutionResult("""{"ok":true}""")
            }
        }

        val controller = AgentController(
            sessionId = "s_plan_retry",
            engine = UniffiHearthEngineAdapter.fromConfig(testConfig()),
            http = retryHttp,
            tools = trackingTools,
            interaction = autoInteract,
            retryConfig = RetryConfig(maxRetries = 3, initialBackoffMs = 5, maxBackoffMs = 20),
        )
        controller.setMode(SessionMode.PLAN)
        val outcome = controller.runTurn("先做规划")
        assertTrue(outcome is TurnOutcome.Done)
        assertEquals("已先输出计划", outcome.finalText)
        assertEquals(false, toolExecuted, "write_note must be blocked in PLAN mode")
        assertEquals(4, retryHttp.requests.size, "429 + 503 + 200(tool) + 200(done)")
        assertTrue(retryHttp.requests[3].body.contains("blocked_by_plan_mode"))
    }
}
