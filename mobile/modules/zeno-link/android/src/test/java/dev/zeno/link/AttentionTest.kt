package dev.zeno.link

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AttentionTest {
  private fun alert(seq: Long, type: AttentionType, ref: String) = Incoming.Alert("e-$seq", seq, 0, Attention(type, "work", ref, null))

  @Test fun `reads attention frames`() {
    val frame = SseFrame("e-42", "attention", """{"seq":42,"type":"chat_permission","domain":"work","ref_id":"r1","ts":"2026-12-24T10:00:00+08:00","session_id":"s_1"}""")
    assertEquals(Incoming.Alert("e-42", 42, 1_798_077_600_000, Attention(AttentionType.CHAT_PERMISSION, "work", "r1", "s_1")), Incoming.of(frame))
    val brief = Incoming.of(SseFrame("e-43", "attention", """{"seq":43,"type":"resolved","domain":"all","ref_id":"r1","ts":"?","resolves":"chat_permission"}""")) as Incoming.Alert
    assertNull(brief.attention.sessionId)
    assertEquals(0L, brief.sentAt)
  }

  @Test fun `a reply is hidden only in its own chat`() {
    val reply = (Incoming.of(SseFrame("e-44", "attention", """{"seq":44,"type":"chat_reply","domain":"work","ref_id":"s_1","ts":"?","session_id":"s_1"}""")) as Incoming.Alert).attention
    assertEquals(Attention(AttentionType.CHAT_REPLY, "work", "s_1", "s_1"), reply)
    assertEquals("chat_reply", reply.toJs()["type"])
    assertTrue(reply.isShownIn("s_1"))
    for (chat in listOf(null, "", "s_2")) assertFalse(reply.isShownIn(chat))
    assertTrue(reply.copy(type = AttentionType.SESSION_FINISHED).isShownIn("s_1"))
    assertFalse(reply.copy(type = AttentionType.CHAT_PERMISSION).isShownIn("s_1"))
  }

  @Test fun `passes over what it does not understand but keeps the cursor`() {
    for (data in listOf("", "[]", "{}", """{"seq":1,"type":"new_type","ref_id":"x"}""", """{"seq":1,"type":"session_proposal","ref_id":"x"}""", """{"seq":1,"type":"resolved","ref_id":""}"""))
      assertEquals(data, Incoming.Unknown("e-1"), Incoming.of(SseFrame("e-1", "attention", data)))
    assertEquals(Incoming.Unknown("e-1"), Incoming.of(SseFrame("e-1", "later", "{}")))
    assertEquals(Incoming.Reset("e-9"), Incoming.of(SseFrame("e-9", "reset", """{"cursor":"e-9"}""")))
    assertNull(Incoming.of(SseFrame("", "attention", "{}")))
  }

  @Test fun `an item settled in the same batch is not shown`() {
    val a = alert(1, AttentionType.CHAT_PERMISSION, "a")
    val b = alert(2, AttentionType.CHAT_PERMISSION, "b")
    val settled = Settled.of(listOf(a, b, alert(3, AttentionType.RESOLVED, "a"), alert(4, AttentionType.RESOLVED, "old")))
    assertEquals(Settled(setOf("a", "old"), listOf(b)), settled)
  }

  @Test fun `what happens to an item after it was settled is shown`() {
    val finished = alert(3, AttentionType.SESSION_FINISHED, "a")
    assertEquals(Settled(setOf("a"), listOf(finished)), Settled.of(listOf(alert(1, AttentionType.CHAT_PERMISSION, "a"), alert(2, AttentionType.RESOLVED, "a"), finished)))
  }

  @Test fun `an item alerts once per batch, with its last event`() {
    val (old, other, new) = listOf(alert(1, AttentionType.CHAT_REPLY, "a"), alert(2, AttentionType.REMINDER_DUE, "b"), alert(3, AttentionType.SESSION_FINISHED, "a"))
    assertEquals(Settled(emptySet(), listOf(other, new)), Settled.of(listOf(old, other, new, Incoming.Reset("e-4"), Incoming.Unknown("e-5"))))
  }
}
