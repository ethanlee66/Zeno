package dev.zeno.link

import java.time.OffsetDateTime
import java.time.format.DateTimeParseException
import org.json.JSONException
import org.json.JSONObject

/** The attention types of design remote-access.md §6, by wire name. */
internal enum class AttentionType(val wire: String) {
  SESSION_PROPOSAL("session_proposal"),
  SESSION_FINISHED("session_finished"),
  TASK_GROUP_DONE("task_group_done"),
  AUTO_WAITING("auto_waiting"),
  REMINDER_DUE("reminder_due"),
  CHAT_PERMISSION("chat_permission"),
  CHAT_REPLY("chat_reply"),
  RESOLVED("resolved");

  companion object {
    fun of(wire: String?) = entries.find { it.wire == wire }
  }
}

internal data class Attention(val type: AttentionType, val domain: String, val refId: String, val sessionId: String?) {
  fun toJs(): Map<String, Any?> = mapOf("type" to type.wire, "domain" to domain, "refId" to refId, "sessionId" to sessionId)

  /** The owner is reading it there anyway. A request for permission still alerts: it waits for an answer. */
  fun isShownIn(open: String?) = (type == AttentionType.CHAT_REPLY || type == AttentionType.SESSION_FINISHED) && refId == open
}

/** What a frame of the event stream means. `cursor` is saved once the frame is handled. */
internal sealed interface Incoming {
  val cursor: String

  data class Alert(override val cursor: String, val seq: Long, val sentAt: Long, val attention: Attention) : Incoming
  data class Reset(override val cursor: String) : Incoming
  /** Of a type this version does not know: passed over, or it would come back on every reconnect. */
  data class Unknown(override val cursor: String) : Incoming

  companion object {
    fun of(frame: SseFrame): Incoming? {
      if (frame.id.isEmpty()) return null
      return when (frame.event) {
        "reset" -> Reset(frame.id)
        "attention" -> alert(frame) ?: Unknown(frame.id)
        else -> Unknown(frame.id)
      }
    }

    private fun alert(frame: SseFrame): Alert? = try {
      val data = JSONObject(frame.data)
      val type = AttentionType.of(data.getString("type"))
      val refId = data.getString("ref_id")
      if (type == null || refId.isEmpty()) null else {
        val session = if (data.isNull("session_id")) null else data.getString("session_id")
        Alert(frame.id, data.getLong("seq"), epochMs(data.optString("ts")), Attention(type, data.optString("domain"), refId, session))
      }
    } catch (_: JSONException) { null }

    private fun epochMs(ts: String): Long = try { OffsetDateTime.parse(ts).toInstant().toEpochMilli() } catch (_: DateTimeParseException) { 0 }
  }
}

/** What a batch leaves to do in the notification shade: first cancel by ref id, then show. */
internal data class Settled(val cancel: Set<String>, val show: List<Incoming.Alert>) {
  companion object {
    /** Items settled later in the same batch are not shown, and of several alerts for one item only the last is. */
    fun of(batch: List<Incoming>): Settled {
      val cancel = LinkedHashSet<String>()
      val show = LinkedHashMap<String, Incoming.Alert>()
      for (alert in batch.filterIsInstance<Incoming.Alert>()) {
        val refId = alert.attention.refId
        show.remove(refId)
        if (alert.attention.type == AttentionType.RESOLVED) cancel += refId else show[refId] = alert
      }
      return Settled(cancel, show.values.toList())
    }
  }
}
