package dev.zeno.link

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class DeltaJoinerTest {
  private val joiner = DeltaJoiner(windowMs = 40)
  private fun delta(seq: Int, text: String) = SseFrame("$seq", "delta", JSONObject().put("text", text).put("seq", seq).toString())
  private fun text(frame: SseFrame?) = JSONObject(frame!!.data).getString("text")

  @Test fun `joins what arrives together`() {
    assertNull(joiner.left(0))
    for ((i, piece) in listOf("\"你", "好\"\n", "🙂").withIndex()) assertEquals(emptyList<SseFrame>(), joiner.add(delta(i + 1, piece), i * 10L))
    assertEquals("counted from the first piece", 15L, joiner.left(25))
    val joined = joiner.flush()!!
    assertEquals("3" to "delta", joined.id to joined.event)
    assertEquals("\"你好\"\n🙂", text(joined))
    assertEquals(setOf("text"), JSONObject(joined.data).keys().asSequence().toSet())
    assertNull(joiner.flush())
    assertNull(joiner.left(30))
  }

  @Test fun `a single piece stays as it came`() {
    joiner.add(delta(7, "a"), 0)
    assertEquals(delta(7, "a"), joiner.flush())
  }

  @Test fun `keeps the order with other events`() {
    joiner.add(delta(1, "a"), 0)
    joiner.add(delta(2, "b"), 1)
    val tool = SseFrame("3", "tool", "{}")
    val out = joiner.add(tool, 2)
    assertEquals(listOf("2", "3"), out.map { it.id })
    assertEquals("ab", text(out[0]))
    assertEquals(listOf(tool), joiner.add(tool, 3))
    joiner.add(delta(4, "c"), 4)
    assertEquals("nothing of the earlier text is left", "c", text(joiner.flush()))
  }

  @Test fun `a steady flow does not hold text back`() {
    val out = (0..100).flatMap { joiner.add(delta(it, "x"), it * 5L) }
    assertEquals(11, out.size)
    assertEquals(9, text(out[0]).length)
    assertEquals(0L, DeltaJoiner(40).apply { add(delta(1, "a"), 0) }.left(500))
  }

  @Test fun `passes on a delta it does not understand`() {
    joiner.add(delta(1, "a"), 0)
    for (data in listOf("", "[]", "{}", """{"text":1}""")) {
      val odd = SseFrame("2", "delta", data)
      assertEquals(odd, joiner.add(odd, 1).last())
    }
    joiner.add(delta(3, "b"), 2)
    joiner.add(SseFrame("", "delta", """{"text":"c"}"""), 3)
    assertEquals("the last number there was", "3", joiner.flush()!!.id)
  }
}
