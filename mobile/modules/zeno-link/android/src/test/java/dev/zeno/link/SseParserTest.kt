package dev.zeno.link

import java.io.IOException
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Test

class SseParserTest {
  private fun parse(text: String): List<SseFrame> = SseParser().let { p -> text.split('\n').mapNotNull(p::feed) }

  @Test fun `reads the frames of the event stream`() {
    val frames = parse(": ping\n\nid: ab-1\nevent: attention\ndata: {\"seq\":1}\n\n: ping\n\nid: ab-2\nevent: reset\ndata: {}\n\n")
    assertEquals(listOf(SseFrame("ab-1", "attention", "{\"seq\":1}"), SseFrame("ab-2", "reset", "{}")), frames)
  }

  @Test fun `follows the SSE rules`() {
    assertEquals(listOf(SseFrame("", "message", "a\n b\n")), parse("data:a\ndata:  b\ndata\n\n"))
    assertEquals("the id stays, the event name does not", listOf(SseFrame("1", "x", "a"), SseFrame("1", "message", "b")), parse("id: 1\nevent: x\ndata: a\n\ndata: b\n\n"))
    assertEquals("no data, no event", emptyList<SseFrame>(), parse("id: 1\nevent: x\n\nretry: 5\nunknown: y\n\n"))
    assertEquals("cut off before the blank line", emptyList<SseFrame>(), parse("id: 1\nevent: x\ndata: a"))
  }

  /** What is read before the stream is over, and the exception that says so. */
  private fun read(text: String, parser: SseParser): Pair<List<SseFrame>, Exception> {
    val frames = mutableListOf<SseFrame>()
    try { Buffer().writeUtf8(text).readEvents(parser) { frames += it } } catch (e: IOException) { return frames to e }
  }

  @Test fun `a chat may send a very long line, the event stream may not`() {
    val long = "x".repeat(5 * 1024 * 1024)
    val text = "event: a\ndata: 1\n\nevent: done\ndata: $long\n\n"
    assertEquals(listOf(SseFrame("", "a", "1")), read(text, SseParser()).first)
    assertEquals(listOf(SseFrame("", "a", "1"), SseFrame("", "done", long)), read(text, SseParser(16 * 1024 * 1024)).first)
  }

  @Test fun `many lines cannot get around the limit`() {
    val (frames, end) = read("data: 12345\n\n" + "data: 12345\n".repeat(3) + "\n", SseParser(12))
    assertEquals(listOf(SseFrame("", "message", "12345")), frames)
    assertEquals("event too long", end.message)
  }

  @Test fun `an event without an id can have none`() {
    val parser = SseParser(keepId = false)
    assertEquals(listOf(SseFrame("1", "message", "a"), SseFrame("", "message", "b")), "id: 1\ndata: a\n\ndata: b\n\n".split('\n').mapNotNull(parser::feed))
  }
}
