package io.github.kexuejin.hearth

import uniffi.hearth_uniffi.HearthSession

/**
 * Production `HearthEnginePort` backed by the gobley-generated UniFFI `HearthSession`
 * (works identically on JVM/Android via JNA and on iOS via Kotlin/Native cinterop).
 */
class UniffiHearthEngineAdapter private constructor(
    private val raw: HearthSession,
) : HearthEnginePort {

    companion object {
        fun fromConfig(config: SessionConfig): UniffiHearthEngineAdapter {
            val json = HearthJson.encodeToString(SessionConfig.serializer(), config)
            return UniffiHearthEngineAdapter(HearthSession.fromConfigJson(json))
        }

        fun fromSnapshot(snapshotJson: String): UniffiHearthEngineAdapter {
            return UniffiHearthEngineAdapter(HearthSession.fromSnapshotJson(snapshotJson))
        }
    }

    override fun pushUserMessage(text: String) = raw.pushUserMessage(text)
    override fun pushUserPartsJson(partsJson: String) = raw.pushUserPartsJson(partsJson)
    override fun stepJson(): String = raw.stepJson()
    override fun feedSseBytes(reqId: String, bytes: ByteArray): String = raw.feedSseBytes(reqId, bytes)
    override fun finishHttp(reqId: String, status: Int, transportError: String?) =
        raw.finishHttp(reqId, status.toUShort(), transportError)
    override fun submitApproval(callId: String, approved: Boolean, reason: String?) =
        raw.submitApproval(callId, approved, reason)
    override fun submitToolResult(callId: String, outputJson: String, isError: Boolean) =
        raw.submitToolResult(callId, outputJson, isError)
    override fun submitUserAnswer(questionId: String, answer: String): Boolean =
        raw.submitUserAnswer(questionId, answer)
    override fun steer(message: String) = raw.steer(message)
    override fun followup(message: String) = raw.followup(message)
    override fun popFollowup(): String? = raw.popFollowup()
    override fun registerSkillMarkdown(markdown: String): String? = raw.registerSkillMarkdown(markdown)
    override fun applyCompaction(summary: String, keepRecentTurns: Int?): Int =
        raw.applyCompaction(summary, keepRecentTurns?.toUInt()).toInt()
    override fun applyCompactionFromSse(sseBytes: ByteArray, keepRecentTurns: Int?): Int =
        raw.applyCompactionFromSse(sseBytes, keepRecentTurns?.toUInt()).toInt()
    override fun setMode(mode: SessionMode) =
        raw.setMode(if (mode == SessionMode.PLAN) "plan" else "normal")
    override fun cancel() = raw.cancel()
    override fun snapshotJson(): String = raw.snapshotJson()
}
