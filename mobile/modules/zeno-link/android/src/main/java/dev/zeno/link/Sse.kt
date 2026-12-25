package dev.zeno.link

import java.io.IOException
import okio.BufferedSource

/** One server-sent event. `id` is the last id seen on the stream, as the SSE rules say. */
internal data class SseFrame(val id: String, val event: String, val data: String)

/**
 * Line-by-line server-sent events parser; comments (`: ping`) and unknown fields yield nothing.
 * `max`: the size of a line and of the data of one event, so a broken server cannot fill the memory.
 * `keepId`: an event without an id has the last one, as the SSE rules say. False: it has none.
 */
internal class SseParser(val max: Int = 64 * 1024, private val keepId: Boolean = true) {
  private var id = ""
  private var event = ""
  private val data = StringBuilder()
  private var hasData = false

  /** Takes a line without its line break; returns the event a blank line completes. */
  fun feed(line: String): SseFrame? {
    if (line.isEmpty()) return complete()
    if (line.startsWith(':')) return null
    val field = line.substringBefore(':')
    val value = line.substringAfter(':', "").removePrefix(" ")
    when (field) {
      "id" -> if ('\u0000' !in value) id = value
      "event" -> event = value
      "data" -> {
        if (data.length + value.length > max) throw IOException("event too long")
        if (hasData) data.append('\n')
        data.append(value)
        hasData = true
      }
    }
    return null
  }

  private fun complete(): SseFrame? {
    val frame = if (hasData) SseFrame(id, event.ifEmpty { "message" }, data.toString()) else null
    event = ""
    if (!keepId) id = ""
    data.setLength(0)
    hasData = false
    return frame
  }
}

/** Reads events until the stream is over, which is always an exception: its end, a timeout, `cancel`, or an event over `parser.max`. */
internal inline fun BufferedSource.readEvents(parser: SseParser, onLine: () -> Unit = {}, onEvent: (SseFrame) -> Unit): Nothing {
  while (true) {
    val line = readUtf8LineStrict(parser.max.toLong())
    onLine()
    parser.feed(line)?.let(onEvent)
  }
}
