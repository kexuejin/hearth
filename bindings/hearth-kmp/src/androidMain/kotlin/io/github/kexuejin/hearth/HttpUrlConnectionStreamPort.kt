package io.github.kexuejin.hearth

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.net.HttpURLConnection
import java.net.URL

/**
 * Zero-dependency Android streaming `HttpStreamPort` built on `HttpURLConnection`.
 * Allows lightweight apps (such as Yuji, without Ktor/OkHttp) to stream SSE immediately,
 * while apps with OkHttp/Ktor can still inject their own `HttpStreamPort`.
 */
class HttpUrlConnectionStreamPort(
    private val connectTimeoutMs: Int = 15_000,
    private val readTimeoutMs: Int = 60_000,
) : HttpStreamPort {

    override suspend fun stream(
        request: HttpRequestSpec,
        onChunk: (ByteArray) -> Unit,
    ): HttpStreamResult = withContext(Dispatchers.IO) {
        var conn: HttpURLConnection? = null
        try {
            conn = (URL(request.url).openConnection() as HttpURLConnection).apply {
                requestMethod = request.method
                connectTimeout = connectTimeoutMs
                readTimeout = readTimeoutMs
                doInput = true
                for (pair in request.headers) {
                    if (pair.size >= 2) {
                        setRequestProperty(pair[0], pair[1])
                    }
                }
                if (request.body.isNotEmpty()) {
                    doOutput = true
                    outputStream.use { it.write(request.body.encodeToByteArray()) }
                }
            }

            val status = conn.responseCode
            if (status >= 400) {
                val errText = conn.errorStream?.use { it.readBytes().decodeToString() }.orEmpty()
                val detail = if (errText.isBlank()) null else "HTTP $status: $errText"
                return@withContext HttpStreamResult(statusCode = status, transportError = detail)
            }

            conn.inputStream.use { input ->
                val buf = ByteArray(4096)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    if (n > 0) {
                        onChunk(buf.copyOf(n))
                    }
                }
            }
            HttpStreamResult(statusCode = status)
        } catch (t: Throwable) {
            HttpStreamResult(statusCode = 0, transportError = t.message ?: t::class.simpleName)
        } finally {
            conn?.disconnect()
        }
    }
}
