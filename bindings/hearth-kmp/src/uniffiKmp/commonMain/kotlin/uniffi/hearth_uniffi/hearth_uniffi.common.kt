

@file:Suppress("RemoveRedundantBackticks")

package uniffi.hearth_uniffi

// Common helper code.
//
// Ideally this would live in a separate .kt file where it can be unittested etc
// in isolation, and perhaps even published as a re-useable package.
//
// However, it's important that the details of how this helper code works (e.g. the
// way that different builtin types are passed across the FFI) exactly match what's
// expected by the Rust code on the other side of the interface. In practice right
// now that means coming from the exact some version of `uniffi` that was used to
// compile the Rust component. The easiest way to ensure this is to bundle the Kotlin
// helpers directly inline like we're doing here.

public class InternalException(message: String) : kotlin.Exception(message)

// Public interface members begin here.


// Interface implemented by anything that can contain an object reference.
//
// Such types expose a `destroy()` method that must be called to cleanly
// dispose of the contained objects. Failure to call this method may result
// in memory leaks.
//
// The easiest way to ensure this method is called is to use the `.use`
// helper method to execute a block and destroy the object at the end.
@OptIn(ExperimentalStdlibApi::class)
public interface Disposable : AutoCloseable {
    public fun destroy()
    override fun close(): Unit = destroy()
    public companion object {
        internal fun destroy(vararg args: Any?) {
            for (arg in args) {
                when (arg) {
                    is Disposable -> arg.destroy()
                    is ArrayList<*> -> {
                        for (idx in arg.indices) {
                            val element = arg[idx]
                            if (element is Disposable) {
                                element.destroy()
                            }
                        }
                    }
                    is Map<*, *> -> {
                        for (element in arg.values) {
                            if (element is Disposable) {
                                element.destroy()
                            }
                        }
                    }
                    is Array<*> -> {
                        for (element in arg) {
                            if (element is Disposable) {
                                element.destroy()
                            }
                        }
                    }
                    is Iterable<*> -> {
                        for (element in arg) {
                            if (element is Disposable) {
                                element.destroy()
                            }
                        }
                    }
                }
            }
        }
    }
}

@OptIn(kotlin.contracts.ExperimentalContracts::class)
public inline fun <T : Disposable?, R> T.use(block: (T) -> R): R {
    kotlin.contracts.contract {
        callsInPlace(block, kotlin.contracts.InvocationKind.EXACTLY_ONCE)
    }
    return try {
        block(this)
    } finally {
        try {
            // N.B. our implementation is on the nullable type `Disposable?`.
            this?.destroy()
        } catch (e: Throwable) {
            // swallow
        }
    }
}

/** Used to instantiate an interface without an actual pointer, for fakes in tests, mostly. */
public object NoPointer













/**
 * Synchronous Sans-IO agent session handle exported to Kotlin and Swift.
 */
public interface HearthSessionInterface {
    
    /**
     * Add a session-scoped JSON-encoded `PermissionRule`.
     */
    @Throws(HearthFfiException::class)
    public fun `addPermissionRuleJson`(`ruleJson`: kotlin.String)
    
    /**
     * Apply a host-generated context summary, replacing older turns while keeping recent turns.
     */
    @Throws(HearthFfiException::class)
    public fun `applyCompaction`(`summary`: kotlin.String, `keepRecentTurns`: kotlin.UInt?): kotlin.UInt
    
    /**
     * Decode raw SSE bytes returned by executing `CompactContext::summary_request`, then apply compaction.
     */
    @Throws(HearthFfiException::class)
    public fun `applyCompactionFromSse`(`sseBytes`: kotlin.ByteArray, `keepRecentTurns`: kotlin.UInt?): kotlin.UInt
    
    /**
     * Cancel the active turn and clear pending work.
     */
    @Throws(HearthFfiException::class)
    public fun `cancel`()
    
    /**
     * Return a JSON-encoded list of `CheckpointSummary` records for this session.
     */
    @Throws(HearthFfiException::class)
    public fun `checkpointsJson`(): kotlin.String
    
    /**
     * Capture an immutable conversation checkpoint and return its ID (e.g. `"cp_1"`).
     */
    @Throws(HearthFfiException::class)
    public fun `createCheckpoint`(`label`: kotlin.String?): kotlin.String
    
    /**
     * Feed raw SSE response bytes; returns a JSON-encoded `Vec<SessionEvent>`.
     */
    @Throws(HearthFfiException::class)
    public fun `feedSseBytes`(`reqId`: kotlin.String, `bytes`: kotlin.ByteArray): kotlin.String
    
    /**
     * Notify the session that the streaming HTTP response finished.
     */
    @Throws(HearthFfiException::class)
    public fun `finishHttp`(`reqId`: kotlin.String, `status`: kotlin.UShort, `transportError`: kotlin.String?)
    
    /**
     * Enqueue a next-turn followup message.
     */
    @Throws(HearthFfiException::class)
    public fun `followup`(`message`: kotlin.String)
    
    /**
     * Fork an independent `HearthSession` starting from `checkpoint_id`.
     */
    @Throws(HearthFfiException::class)
    public fun `forkFromCheckpoint`(`checkpointId`: kotlin.String): HearthSession
    
    /**
     * Return a JSON-encoded `SessionMetrics` observability snapshot.
     */
    @Throws(HearthFfiException::class)
    public fun `metricsJson`(): kotlin.String
    
    /**
     * Pop the next queued followup message, if any.
     */
    @Throws(HearthFfiException::class)
    public fun `popFollowup`(): kotlin.String?
    
    /**
     * Append a user message and arm the session for the next `step()`.
     */
    @Throws(HearthFfiException::class)
    public fun `pushUserMessage`(`text`: kotlin.String)
    
    /**
     * Append a multimodal user turn from a JSON-encoded `Vec<UserPart>` (`text` / `image_base64`).
     */
    @Throws(HearthFfiException::class)
    public fun `pushUserPartsJson`(`partsJson`: kotlin.String)
    
    /**
     * Register a `SKILL.md` document for Level-1/Level-2 progressive disclosure.
     */
    @Throws(HearthFfiException::class)
    public fun `registerSkillMarkdown`(`markdown`: kotlin.String): kotlin.String?
    
    /**
     * Hot-remove a registered tool by name; returns `true` if removed.
     */
    @Throws(HearthFfiException::class)
    public fun `removeTool`(`name`: kotlin.String): kotlin.Boolean
    
    /**
     * Rewind the session back to `checkpoint_id` and return to `Idle`.
     */
    @Throws(HearthFfiException::class)
    public fun `rewindToCheckpoint`(`checkpointId`: kotlin.String)
    
    /**
     * Switch execution mode (`"normal"` or read-only `"plan"`).
     */
    @Throws(HearthFfiException::class)
    public fun `setMode`(`mode`: kotlin.String)
    
    /**
     * Serialize the full session state to JSON for persistence across app restarts.
     */
    @Throws(HearthFfiException::class)
    public fun `snapshotJson`(): kotlin.String
    
    /**
     * Spawn an isolated child `HearthSession` from a JSON-encoded `SubagentSpec`.
     */
    @Throws(HearthFfiException::class)
    public fun `spawnSubagentJson`(`specJson`: kotlin.String): HearthSession
    
    /**
     * Enqueue a step-boundary steer message ("change course NOW").
     */
    @Throws(HearthFfiException::class)
    public fun `steer`(`message`: kotlin.String)
    
    /**
     * Advance the state machine and return a JSON-encoded `StepOutput`.
     */
    @Throws(HearthFfiException::class)
    public fun `stepJson`(): kotlin.String
    
    /**
     * Resolve a pending high-risk tool approval request.
     */
    @Throws(HearthFfiException::class)
    public fun `submitApproval`(`callId`: kotlin.String, `approved`: kotlin.Boolean, `reason`: kotlin.String?)
    
    /**
     * Resolve a pending approval request, optionally remembering an approval for the session.
     */
    @Throws(HearthFfiException::class)
    public fun `submitApprovalWithRemember`(`callId`: kotlin.String, `approved`: kotlin.Boolean, `rememberForSession`: kotlin.Boolean, `reason`: kotlin.String?)
    
    /**
     * Feed a completed tool execution result back into the session.
     */
    @Throws(HearthFfiException::class)
    public fun `submitToolResult`(`callId`: kotlin.String, `outputJson`: kotlin.String, `isError`: kotlin.Boolean)
    
    /**
     * Resolve a pending `ask_user` question; returns `false` if `question_id` is stale or unknown.
     */
    @Throws(HearthFfiException::class)
    public fun `submitUserAnswer`(`questionId`: kotlin.String, `answer`: kotlin.String): kotlin.Boolean
    
    /**
     * Hot-add or update a single JSON-encoded `ToolSpec` on a live session.
     */
    @Throws(HearthFfiException::class)
    public fun `upsertToolJson`(`specJson`: kotlin.String)
    
    public companion object
}


/**
 * Synchronous Sans-IO agent session handle exported to Kotlin and Swift.
 */
public expect open class HearthSession: Disposable, HearthSessionInterface {
    /**
     * This constructor can be used to instantiate a fake object. Only used for tests. Any
     * attempt to actually use an object constructed this way will fail as there is no
     * connected Rust object.
     */
    @Suppress("ConvertSecondaryConstructorToPrimary")
    public constructor(noPointer: NoPointer)

    

    override fun destroy()
    override fun close()

    
    /**
     * Add a session-scoped JSON-encoded `PermissionRule`.
     */
    @Throws(HearthFfiException::class)
    public override fun `addPermissionRuleJson`(`ruleJson`: kotlin.String)
    
    /**
     * Apply a host-generated context summary, replacing older turns while keeping recent turns.
     */
    @Throws(HearthFfiException::class)
    public override fun `applyCompaction`(`summary`: kotlin.String, `keepRecentTurns`: kotlin.UInt?): kotlin.UInt
    
    /**
     * Decode raw SSE bytes returned by executing `CompactContext::summary_request`, then apply compaction.
     */
    @Throws(HearthFfiException::class)
    public override fun `applyCompactionFromSse`(`sseBytes`: kotlin.ByteArray, `keepRecentTurns`: kotlin.UInt?): kotlin.UInt
    
    /**
     * Cancel the active turn and clear pending work.
     */
    @Throws(HearthFfiException::class)
    public override fun `cancel`()
    
    /**
     * Return a JSON-encoded list of `CheckpointSummary` records for this session.
     */
    @Throws(HearthFfiException::class)
    public override fun `checkpointsJson`(): kotlin.String
    
    /**
     * Capture an immutable conversation checkpoint and return its ID (e.g. `"cp_1"`).
     */
    @Throws(HearthFfiException::class)
    public override fun `createCheckpoint`(`label`: kotlin.String?): kotlin.String
    
    /**
     * Feed raw SSE response bytes; returns a JSON-encoded `Vec<SessionEvent>`.
     */
    @Throws(HearthFfiException::class)
    public override fun `feedSseBytes`(`reqId`: kotlin.String, `bytes`: kotlin.ByteArray): kotlin.String
    
    /**
     * Notify the session that the streaming HTTP response finished.
     */
    @Throws(HearthFfiException::class)
    public override fun `finishHttp`(`reqId`: kotlin.String, `status`: kotlin.UShort, `transportError`: kotlin.String?)
    
    /**
     * Enqueue a next-turn followup message.
     */
    @Throws(HearthFfiException::class)
    public override fun `followup`(`message`: kotlin.String)
    
    /**
     * Fork an independent `HearthSession` starting from `checkpoint_id`.
     */
    @Throws(HearthFfiException::class)
    public override fun `forkFromCheckpoint`(`checkpointId`: kotlin.String): HearthSession
    
    /**
     * Return a JSON-encoded `SessionMetrics` observability snapshot.
     */
    @Throws(HearthFfiException::class)
    public override fun `metricsJson`(): kotlin.String
    
    /**
     * Pop the next queued followup message, if any.
     */
    @Throws(HearthFfiException::class)
    public override fun `popFollowup`(): kotlin.String?
    
    /**
     * Append a user message and arm the session for the next `step()`.
     */
    @Throws(HearthFfiException::class)
    public override fun `pushUserMessage`(`text`: kotlin.String)
    
    /**
     * Append a multimodal user turn from a JSON-encoded `Vec<UserPart>` (`text` / `image_base64`).
     */
    @Throws(HearthFfiException::class)
    public override fun `pushUserPartsJson`(`partsJson`: kotlin.String)
    
    /**
     * Register a `SKILL.md` document for Level-1/Level-2 progressive disclosure.
     */
    @Throws(HearthFfiException::class)
    public override fun `registerSkillMarkdown`(`markdown`: kotlin.String): kotlin.String?
    
    /**
     * Hot-remove a registered tool by name; returns `true` if removed.
     */
    @Throws(HearthFfiException::class)
    public override fun `removeTool`(`name`: kotlin.String): kotlin.Boolean
    
    /**
     * Rewind the session back to `checkpoint_id` and return to `Idle`.
     */
    @Throws(HearthFfiException::class)
    public override fun `rewindToCheckpoint`(`checkpointId`: kotlin.String)
    
    /**
     * Switch execution mode (`"normal"` or read-only `"plan"`).
     */
    @Throws(HearthFfiException::class)
    public override fun `setMode`(`mode`: kotlin.String)
    
    /**
     * Serialize the full session state to JSON for persistence across app restarts.
     */
    @Throws(HearthFfiException::class)
    public override fun `snapshotJson`(): kotlin.String
    
    /**
     * Spawn an isolated child `HearthSession` from a JSON-encoded `SubagentSpec`.
     */
    @Throws(HearthFfiException::class)
    public override fun `spawnSubagentJson`(`specJson`: kotlin.String): HearthSession
    
    /**
     * Enqueue a step-boundary steer message ("change course NOW").
     */
    @Throws(HearthFfiException::class)
    public override fun `steer`(`message`: kotlin.String)
    
    /**
     * Advance the state machine and return a JSON-encoded `StepOutput`.
     */
    @Throws(HearthFfiException::class)
    public override fun `stepJson`(): kotlin.String
    
    /**
     * Resolve a pending high-risk tool approval request.
     */
    @Throws(HearthFfiException::class)
    public override fun `submitApproval`(`callId`: kotlin.String, `approved`: kotlin.Boolean, `reason`: kotlin.String?)
    
    /**
     * Resolve a pending approval request, optionally remembering an approval for the session.
     */
    @Throws(HearthFfiException::class)
    public override fun `submitApprovalWithRemember`(`callId`: kotlin.String, `approved`: kotlin.Boolean, `rememberForSession`: kotlin.Boolean, `reason`: kotlin.String?)
    
    /**
     * Feed a completed tool execution result back into the session.
     */
    @Throws(HearthFfiException::class)
    public override fun `submitToolResult`(`callId`: kotlin.String, `outputJson`: kotlin.String, `isError`: kotlin.Boolean)
    
    /**
     * Resolve a pending `ask_user` question; returns `false` if `question_id` is stale or unknown.
     */
    @Throws(HearthFfiException::class)
    public override fun `submitUserAnswer`(`questionId`: kotlin.String, `answer`: kotlin.String): kotlin.Boolean
    
    /**
     * Hot-add or update a single JSON-encoded `ToolSpec` on a live session.
     */
    @Throws(HearthFfiException::class)
    public override fun `upsertToolJson`(`specJson`: kotlin.String)
    

    public companion object {
        
        /**
         * Create a new session from a JSON-encoded `SessionConfig`.
         */
        @Throws(HearthFfiException::class)
        public fun `fromConfigJson`(`configJson`: kotlin.String): HearthSession
        
        /**
         * Restore a previously suspended session from `to_json()`.
         */
        @Throws(HearthFfiException::class)
        public fun `fromSnapshotJson`(`snapshotJson`: kotlin.String): HearthSession
        
    }
    
}






/**
 * Errors surfaced across the Hearth FFI boundary.
 */
public sealed class HearthFfiException: kotlin.Exception() {
    
    /**
     * Invalid JSON configuration or snapshot payload.
     */
    public class InvalidPayload(
        /**
         * Diagnostic description.
         */
        public val `detail`: kotlin.String,
    ) : HearthFfiException() {
        override val message: String
            get() = "detail=${ `detail` }"
    }
    
    /**
     * Internal session lock was poisoned.
     */
    public class Internal(
    ) : HearthFfiException() {
        override val message: String
            get() = ""
    }
    
}







/**
 * Every canonical `snake_case` error code in `hearth-proto::ErrorCode::ALL`.
 */
public expect fun `errorCodes`(): List<kotlin.String>

/**
 * JSON-encoded array of all 22 built-in declarative `ProviderPreset` entries.
 */
public expect fun `providerPresetsJson`(): kotlin.String

/**
 * Build a JSON-encoded `SessionConfig` from a preset id or alias (e.g. `"claude"`, `"gemini"`, `"deepseek"`, `"ollama"`).
 */
@Throws(HearthFfiException::class)
public expect fun `sessionConfigFromPresetJson`(`presetId`: kotlin.String, `apiKey`: kotlin.String, `modelOverride`: kotlin.String?, `baseUrlOverride`: kotlin.String?, `systemPrompt`: kotlin.String): kotlin.String

