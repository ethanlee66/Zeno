package dev.zeno.link

import android.os.SystemClock
import android.util.Log
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel as Queue
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.onTimeout
import kotlinx.coroutines.selects.select
import okhttp3.Call
import org.json.JSONException
import org.json.JSONObject

internal sealed interface ChatSignal {
  data object Open : ChatSignal
  class Frame(val frame: SseFrame) : ChatSignal
  /** `reason` as in the JS contract. */
  class End(val reason: String, val reply: Reply? = null, val status: Int? = reply?.status) : ChatSignal
}

/** The answer to one chat request, read on a thread of its own. The last signal is always a [ChatSignal.End]. */
internal class ChatStream(private val calls: List<Call>) {
  val signals = Queue<ChatSignal>(Queue.UNLIMITED)
  /** JS was told that it is open. */
  var opened = false

  fun close() = calls.forEach(Call::cancel)
}

/** The chat answers under way, by the id JS chose. `tell` gets the fields of the JS event `stream`. */
@OptIn(ExperimentalCoroutinesApi::class)
internal class ChatStreams(
  private val tell: (Map<String, Any?>) -> Unit,
  private val onRevoked: (Paired) -> Unit,
  private val now: () -> Long = SystemClock::elapsedRealtime,
) {
  private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default + CoroutineExceptionHandler { _, e -> Log.w("ZenoLink", "stream failed: ${e.javaClass.name}") })
  /** Also the lock under which JS is told, so that nothing is said about a stream after it was closed. */
  private val streams = HashMap<String, ChatStream>()

  /** `start` returns null when there is nothing to ask; it runs under the lock, so [endAll] cannot miss its stream. */
  fun open(id: String, start: () -> Pair<Paired, ChatStream>?) = synchronized(streams) {
    if (id in streams) throw LinkException(LinkError.FAILED)
    val (paired, stream) = start() ?: return tell(end(id, ChatSignal.End("refused")))
    streams[id] = stream
    scope.launch { forward(id, stream, paired) }
    Unit
  }

  fun close(id: String) { synchronized(streams) { streams.remove(id) }?.close() }

  /** The pairing is over: the streams end as if the connection had broken. */
  fun endAll() = synchronized(streams) {
    for ((id, stream) in streams) {
      stream.close()
      tell(end(id, if (stream.opened) ChatSignal.End("closed", status = 200) else ChatSignal.End("unreachable")))
    }
    streams.clear()
  }

  /** Nobody is listening any more. */
  fun closeAll() = synchronized(streams) {
    streams.values.forEach(ChatStream::close)
    streams.clear()
  }

  private suspend fun forward(id: String, stream: ChatStream, paired: Paired) {
    val joiner = DeltaJoiner()
    while (true) {
      val left = joiner.left(now())
      val signal = if (left == null) stream.signals.receive() else select<ChatSignal?> {
        stream.signals.onReceive { it }
        onTimeout(left) { null }
      }
      when (signal) {
        null -> joiner.flush()?.let { say(id, stream, frame(id, it)) }
        ChatSignal.Open -> say(id, stream, mapOf("id" to id, "kind" to "open")) { stream.opened = true }
        is ChatSignal.Frame -> joiner.add(signal.frame, now()).forEach { say(id, stream, frame(id, it)) }
        is ChatSignal.End -> {
          joiner.flush()?.let { say(id, stream, frame(id, it)) }
          say(id, stream, end(id, signal)) { streams.remove(id) }
          if (signal.reply?.isRevoked == true) onRevoked(paired)
          return
        }
      }
    }
  }

  private fun say(id: String, stream: ChatStream, event: Map<String, Any?>, also: () -> Unit = {}) = synchronized(streams) {
    if (streams[id] === stream) {
      also()
      tell(event)
    }
  }

  private fun frame(id: String, frame: SseFrame) =
    mapOf("id" to id, "kind" to "frame", "event" to frame.event, "data" to frame.data, "seq" to frame.id.toLongOrNull()?.toDouble())

  private fun end(id: String, end: ChatSignal.End) =
    mapOf("id" to id, "kind" to "end", "reason" to end.reason, "status" to end.status, "body" to end.reply?.body)
}

/**
 * Joins the `delta` frames that arrive within `windowMs` of the first one: an answer comes in hundreds of tiny pieces,
 * and each one would wake JS. Every other frame goes out at once, after the text that came before it.
 */
internal class DeltaJoiner(private val windowMs: Long = 40) {
  private var first: SseFrame? = null
  private val text = StringBuilder()
  private var pieces = 0
  private var seq = ""
  private var since = 0L

  /** What is to be passed on now, in order. */
  fun add(frame: SseFrame, now: Long): List<SseFrame> {
    val piece = if (frame.event == "delta") textOf(frame.data) else null
    if (piece == null) return listOfNotNull(flush(), frame)
    if (first == null) {
      first = frame
      since = now
    }
    text.append(piece)
    pieces++
    if (frame.id.isNotEmpty()) seq = frame.id
    // Also checked here: while frames keep coming, no wait for the time to be up ever ends.
    return if (now - since >= windowMs) listOfNotNull(flush()) else emptyList()
  }

  /** Milliseconds until [flush] is due, null when nothing is held back. */
  fun left(now: Long): Long? = if (first == null) null else (since + windowMs - now).coerceAtLeast(0)

  fun flush(): SseFrame? {
    val held = first ?: return null
    val joined = if (pieces == 1) held else SseFrame(seq, held.event, JSONObject().put("text", text.toString()).toString())
    first = null
    text.setLength(0)
    pieces = 0
    seq = ""
    return joined
  }

  /** Null for a delta of a form this version does not know; it is passed on as it is. */
  private fun textOf(data: String): String? = try { JSONObject(data).opt("text") as? String } catch (_: JSONException) { null }
}
