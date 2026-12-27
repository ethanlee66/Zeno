package dev.zeno.link

import android.os.SystemClock
import expo.modules.kotlin.exception.CodedException
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.InterruptedIOException
import java.net.UnknownHostException
import java.security.cert.CertPathValidatorException
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLPeerUnverifiedException
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import okhttp3.Call
import okhttp3.Callback
import okhttp3.ConnectionPool
import okhttp3.Dispatcher
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.Response
import okhttp3.ResponseBody
import okio.BufferedSink
import org.json.JSONException
import org.json.JSONObject

/** `LinkErrorCode` of the JS contract. The messages are fixed, so nothing of a request can end up in one. */
internal enum class LinkError(val code: String, val text: String) {
  BAD_CODE("bad_code", "Not a Zeno pairing code"),
  PAIRING_INVALID("pairing_invalid", "The pairing code has expired or was used"),
  RATE_LIMITED("rate_limited", "Too many attempts"),
  DNS_FAILED("dns_failed", "The computer address could not be resolved"),
  TLS_ERROR("tls_error", "Secure certificate verification failed"),
  FORBIDDEN_HOST("forbidden_host", "The computer rejected this address"),
  FORBIDDEN_PUBLIC("forbidden_public", "Public entry points are not accepted"),
  FORBIDDEN("forbidden", "The computer rejected the request"),
  REMOTE_OFF("remote_off", "Remote access is not enabled on the computer"),
  UNREACHABLE("unreachable", "The computer cannot be reached"),
  TIMEOUT("timeout", "The computer did not answer in time"),
  NOT_PAIRED("not_paired", "This phone is not paired"),
  FAILED("failed", "The request failed"),
}

internal class LinkException(val error: LinkError) : CodedException(error.code, error.text, null)

internal class Reply(val status: Int, val body: String) {
  val json: JSONObject? by lazy { try { JSONObject(body) } catch (_: JSONException) { null } }
  val code: String? get() = json?.optString("code")
  /** Zeno itself refused the token. A 401 of anything else in between (portal, proxy) says nothing about the pairing. */
  val isRevoked get() = status == 401 && json?.opt("ok") == false && code == "unauthorized"
}

internal sealed interface Signal {
  /** The stream is open. `serverTime`: epoch ms by the computer's clock, to tell missed events from new ones. */
  class Open(val serverTime: Long?) : Signal
  class Frame(val frame: SseFrame) : Signal
  sealed interface End : Signal
  data object Broken : End
  data object Revoked : End
  class Refused(val retryAfterMs: Long) : End
}

/** One request for the event stream, read on a thread of its own. The last signal is always a [Signal.End]. */
internal class EventStream(private val call: Call) {
  val signals = Channel<Signal>(Channel.UNLIMITED)
  /** `elapsedRealtime` when something last arrived, pings included; when it was started before that. */
  @Volatile var heardAt = SystemClock.elapsedRealtime()
    private set

  fun heard() { heardAt = SystemClock.elapsedRealtime() }
  fun close() = call.cancel()
}

/** Https only (`PairUri` admits nothing else), no redirects: they could carry the token to another host. Never sends `Origin`, never logs. */
@OptIn(ExperimentalCoroutinesApi::class)
internal class LinkHttp {
  private val io = CoroutineScope(SupervisorJob() + Dispatchers.IO)
  /** Every open chat answer blocks a thread. These are extra ones, so chats never keep the event stream waiting. */
  private val chatIo = CoroutineScope(SupervisorJob() + Dispatchers.IO.limitedParallelism(32))

  private val calls = OkHttpClient.Builder()
    .followRedirects(false)
    .followSslRedirects(false)
    .protocols(listOf(Protocol.HTTP_2, Protocol.HTTP_1_1))
    .connectTimeout(25, TimeUnit.SECONDS)
    .pingInterval(20, TimeUnit.SECONDS)
    // Keep warm HTTP/2 connections across polls (20–30 s) so high-RTT relays avoid repeated TLS handshakes;
    // network changes explicitly evict the pool via `forgetConnections()`.
    .connectionPool(ConnectionPool(5, 90, TimeUnit.SECONDS))
    .build()

  /** Pings come every 25 s, so a minute of silence means a dead connection. Dedicated HTTP/1.1 sockets keep SSE isolated. */
  private val streams = calls.newBuilder()
    .protocols(listOf(Protocol.HTTP_1_1))
    .pingInterval(0, TimeUnit.SECONDS)
    .connectionPool(ConnectionPool(0, 1, TimeUnit.SECONDS))
    .readTimeout(60, TimeUnit.SECONDS)
    .build()

  /** A queue of their own: OkHttp runs five requests per host at a time, and slow files must not hold up an approval. */
  private val files = calls.newBuilder().dispatcher(Dispatcher()).build()

  private val seen = SeenReplies()

  suspend fun pair(origin: String, secret: String, name: String): Reply {
    val body = JSONObject().put("secret", secret).put("name", name).toString()
    return send(Request.Builder().url("$origin/api/remote/pair").post(JsonBody(body)).build(), 20_000)
  }

  suspend fun request(paired: Paired, method: String, path: String, body: String?, timeoutMs: Long, sendId: String?): Reply {
    val url = apiUrl(paired.origin, path) ?: throw LinkException(LinkError.FAILED)
    val request = Request.Builder().url(url).bearer(paired)
    if (sendId != null) request.sendId(sendId)
    when {
      method == "GET" && body == null -> return fetch(paired, request.build(), timeoutMs)
      method == "POST" -> request.post(JsonBody(body ?: "{}"))
      else -> throw LinkException(LinkError.FAILED)
    }
    return send(request.build(), timeoutMs)
  }

  /** A GET. An answer the phone already has is not sent again; it reads like any other. */
  private suspend fun fetch(paired: Paired, request: Request, timeoutMs: Long): Reply {
    val url = request.url.toString()
    val known = seen.find(paired, url) ?: return send(request, timeoutMs) { it.keep(paired, url) }
    return send(request.newBuilder().header("If-None-Match", known.etag).build(), timeoutMs) {
      if (it.code == 304) Reply(200, known.body) else it.keep(paired, url)
    }
  }
  private fun Response.keep(paired: Paired, url: String): Reply? =
    reply()?.also { if (it.status == 200) seen.keep(paired, url, header("ETag"), it.body) }

  suspend fun upload(paired: Paired, path: String, length: Long, input: InputStream, timeoutMs: Long): Reply {
    val url = uploadUrl(paired.origin, path) ?: throw LinkException(LinkError.FAILED)
    return send(Request.Builder().url(url).bearer(paired).post(FileBody(length, input)).build(), timeoutMs, files)
  }

  /** An attachment or a deliverable. The body of a 200 goes to `file`, and the reply has none. */
  suspend fun download(paired: Paired, path: String, file: File, timeoutMs: Long): Reply {
    val url = attachmentUrl(paired.origin, path, segments = 2) ?: deliverableUrl(paired.origin, path) ?: throw LinkException(LinkError.FAILED)
    return send(Request.Builder().url(url).bearer(paired).build(), timeoutMs, files) { response ->
      if (response.code != 200) response.reply() else response.body?.takeIf { it.byteStream().copyUpTo(MAX_FILE, file) }?.let { Reply(200, "") }
    }
  }

  /** `read` returns null for an answer that is too large. */
  private suspend fun send(request: Request, timeoutMs: Long, client: OkHttpClient = calls, read: (Response) -> Reply? = { it.reply() }): Reply {
    val call = client.newBuilder()
      .callTimeout(timeoutMs, TimeUnit.MILLISECONDS)
      .readTimeout(timeoutMs, TimeUnit.MILLISECONDS)
      .writeTimeout(timeoutMs, TimeUnit.MILLISECONDS)
      .build()
      .newCall(request)
    return suspendCancellableCoroutine { waiting ->
      waiting.invokeOnCancellation { call.cancel() }
      call.enqueue(object : Callback {
        override fun onFailure(call: Call, e: IOException) =
          waiting.resumeWithException(LinkException(classifyFailure(e)))

        override fun onResponse(call: Call, response: Response) {
          val reply = try {
            response.use(read)
          } catch (e: IOException) { return onFailure(call, e) }
          if (reply != null) waiting.resume(reply) else waiting.resumeWithException(LinkException(LinkError.FAILED))
        }
      })
    }
  }

  /** `onEvent` runs on the reading thread, before the event is passed on. */
  fun events(paired: Paired, cursor: String?, onEvent: () -> Unit): EventStream {
    val url = "${paired.origin}/api/remote/events".toHttpUrl().newBuilder().addQueryParameter("after", cursor.orEmpty()).build()
    val call = streams.newCall(
      Request.Builder().url(url).bearer(paired)
        .acceptEvents()
        .build(),
    )
    val stream = EventStream(call)
    io.launch { stream.signals.trySend(try { read(call, stream, onEvent) } catch (_: Exception) { Signal.Broken }) }
    return stream
  }

  private fun read(call: Call, stream: EventStream, onEvent: () -> Unit): Signal.End = call.execute().use { response ->
    val body = response.body ?: return Signal.Broken
    if (!response.isEventStream) {
      if (body.textUpTo(MAX_ERROR)?.let { Reply(response.code, it).isRevoked } == true) return Signal.Revoked
      return Signal.Refused((response.header("Retry-After")?.toLongOrNull() ?: 0).coerceIn(0, 600) * 1000)
    }
    stream.heard()
    stream.signals.trySend(Signal.Open(response.headers.getDate("Date")?.time))
    body.source().readEvents(SseParser(), onLine = stream::heard) {
      onEvent()
      stream.signals.trySend(Signal.Frame(it))
    }
  }

  /** Sends a chat request and reads its answer. Null when the request is not allowed. */
  fun chat(paired: Paired, path: String, body: String, sendId: String?): ChatStream? {
    val url = apiUrl(paired.origin, path) ?: return null
    if (sendId != null && !isSendId(sendId)) return null
    val request = Request.Builder().url(url).bearer(paired).acceptEvents().post(JsonBody(body))
    if (sendId != null) request.sendId(sendId)
    val call = streams.newCall(request.build())
    val stream = ChatStream(call)
    chatIo.launch { stream.signals.trySend(readChat(call, stream)) }
    return stream
  }

  private fun readChat(call: Call, stream: ChatStream): ChatSignal.End {
    var status: Int? = null
    var open = false
    return try {
      call.execute().use { response ->
        status = response.code
        if (!response.isEventStream) return ChatSignal.End("refused", response.body?.textUpTo(MAX_ERROR)?.let { Reply(response.code, it) }, response.code)
        open = true
        stream.signals.trySend(ChatSignal.Open)
        // The last event repeats the whole answer. Events without an id are not part of the numbered log.
        response.body!!.source().readEvents(SseParser(MAX_CHAT_EVENT, keepId = false)) { stream.signals.trySend(ChatSignal.Frame(it)) }
      }
    } catch (e: Exception) {
      when {
        open -> ChatSignal.End("closed", status = status)
        status != null -> ChatSignal.End("refused", status = status)
        else -> ChatSignal.End(if (e is InterruptedIOException) "timeout" else "unreachable")
      }
    }
  }

  fun cancelRequests() {
    calls.dispatcher.cancelAll()
    files.dispatcher.cancelAll()
  }
  /** When a pairing ends. */
  fun forgetReplies() = seen.forget()
  /** After a network change: pooled connections belong to the old one. */
  fun forgetConnections() = calls.connectionPool.evictAll()

  private fun Request.Builder.bearer(paired: Paired) = header("Authorization", "Bearer ${paired.token}")
  // Compression would let a proxy hold events back.
  private fun Request.Builder.acceptEvents() = header("Accept", "text/event-stream").header("Accept-Encoding", "identity")
  private fun Request.Builder.sendId(id: String) = header("X-Zeno-Send-Id", id.takeIf(::isSendId) ?: throw LinkException(LinkError.FAILED))

  /** One shot: OkHttp may try another address, but never sends a body twice, or an approval could count twice. */
  private class JsonBody(text: String) : RequestBody() {
    private val bytes = text.toByteArray()
    override fun contentType(): MediaType = JSON
    override fun contentLength() = bytes.size.toLong()
    override fun isOneShot() = true
    override fun writeTo(sink: BufferedSink) { sink.write(bytes) }
  }

  companion object {
    private const val MAX_BODY = 8L * 1024 * 1024
    private const val MAX_ERROR = 64L * 1024
    private const val MAX_CHAT_EVENT = 16 * 1024 * 1024
    const val MAX_FILE = 25L * 1024 * 1024
    private val PAIR_PATH = listOf("api", "remote", "pair")
    private val ATTACHMENTS = listOf("api", "chat", "attachments")
    /** Domain, card, index. Like the computer's own rule, nothing encoded that could change the path. */
    private val DELIVERABLE = Regex("/api/deliverables/([^/?#\\\\]+)/([^/?#\\\\]+)/[0-9]{1,6}")
    private val HIDDEN_PATH = Regex("%2f|%5c|%2e", RegexOption.IGNORE_CASE)
    private const val TRANSCRIBE = "/api/voice/transcribe"
    private val JSON = "application/json".toMediaType()
    private val TOKEN = Regex("zrt_[A-Za-z0-9_-]{16,256}")
    private val SEND_ID = Regex("[A-Za-z0-9_-]{8,64}")

    /** Checked before use: OkHttp quotes a header value it cannot send in its exception. */
    fun isToken(text: String) = TOKEN.matches(text)
    fun isSendId(text: String) = SEND_ID.matches(text)

    /** Maps a transport exception to a fixed, secret-free error code. */
    fun classifyFailure(e: Throwable): LinkError {
      val chain = generateSequence(e) { it.cause }.toList()
      return when {
        chain.any { it is LocalFileException } -> LinkError.FAILED
        chain.any { it is UnknownHostException } -> LinkError.DNS_FAILED
        // A connection cut later on is an `SSLException` too, but says nothing about the certificate.
        chain.any { it is SSLHandshakeException || it is SSLPeerUnverifiedException || it is CertPathValidatorException } -> LinkError.TLS_ERROR
        chain.any { it is InterruptedIOException } -> LinkError.TIMEOUT
        else -> LinkError.UNREACHABLE
      }
    }

    /** Null unless `path` stays on the computer and below `/api/`. Pairing answers with a token, so JS cannot call it. */
    fun apiUrl(origin: String, path: String): HttpUrl? {
      if (!path.startsWith("/api/") || '#' in path) return null
      val url = "$origin$path".toHttpUrlOrNull() ?: return null
      val sameOrigin = url.newBuilder().encodedPath("/").query(null).build() == origin.toHttpUrl()
      return url.takeIf { sameOrigin && it.encodedPath.startsWith("/api/") && it.pathSegments != PAIR_PATH }
    }

    /** Like [apiUrl], and exactly `segments` names below `/api/chat/attachments/`: the session, then the file. */
    fun attachmentUrl(origin: String, path: String, segments: Int): HttpUrl? = apiUrl(origin, path)?.takeIf { url ->
      val names = url.pathSegments
      names.size == ATTACHMENTS.size + segments && names.take(ATTACHMENTS.size) == ATTACHMENTS &&
        names.drop(ATTACHMENTS.size).none { it.isEmpty() || '/' in it || '\\' in it }
    }

    /** Where a file of the phone may go. */
    fun uploadUrl(origin: String, path: String): HttpUrl? {
      // Compared as written, so nothing encoded or relative gets there.
      if (path.substringBefore('?') == TRANSCRIBE) return apiUrl(origin, path)
      return attachmentUrl(origin, path, segments = 1)
    }

    fun isAttachment(path: String) = path.startsWith("/api/chat/attachments/")

    fun deliverableUrl(origin: String, path: String): HttpUrl? {
      val names = DELIVERABLE.matchEntire(path)?.groupValues?.drop(1) ?: return null
      if (HIDDEN_PATH.containsMatchIn(path) || names.any { it == "." || it == ".." }) return null
      return apiUrl(origin, path)
    }

    private val Response.isEventStream get() = code == 200 && body?.contentType()?.let { "${it.type}/${it.subtype}" } == "text/event-stream"
    private fun Response.reply(): Reply? = body?.textUpTo(MAX_BODY)?.let { Reply(code, it) }

    /** Null when the body is larger than `max`. */
    private fun ResponseBody.textUpTo(max: Long): String? = source().run { if (request(max + 1)) null else buffer.readUtf8() }
  }
}
