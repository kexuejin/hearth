package io.github.kexuejin.hearth

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.net.URI
import java.net.http.HttpClient
import java.net.http.HttpRequest
import java.net.http.HttpResponse
import java.time.Duration

/**
 * Zero-dependency JVM streaming `HttpStreamPort` built on `java.net.http.HttpClient` (JDK 11+).
 * Ready to use out of the box on Desktop / Server JVM hosts without pulling in Ktor or OkHttp.
 */
class JdkHttpStreamPort(
    private val client: HttpClient = HttpClient.newBuilder()
        .connectTimeout(Duration.ofSeconds(15))
        .build(),
    private val requestTimeout: Duration = Duration.ofSeconds(60),
) : HttpStreamPort {

    override suspend fun stream(
        request: HttpRequestSpec,
        onChunk: (ByteArray) -> Unit,
    ): HttpStreamResult = withContext(Dispatchers.IO) {
        try {
            val builder = HttpRequest.newBuilder()
                .uri(URI.create(request.url))
                .timeout(requestTimeout)
                .method(request.method, HttpRequest.BodyPublishers.ofString(request.body))
            for (pair in request.headers) {
                if (pair.size >= 2) {
                    builder.header(pair[0], pair[1])
                }
            }

            val response = client.send(builder.build(), HttpResponse.BodyHandlers.ofInputStream())
            val status = response.statusCode()
            response.body().use { input ->
                if (status >= 400) {
                    val errText = input.readAllBytes().decodeToString()
                    val detail = if (errText.isBlank()) null else "HTTP $status: $errText"
                    return@withContext HttpStreamResult(statusCode = status, transportError = detail)
                }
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
        }
    }
}
