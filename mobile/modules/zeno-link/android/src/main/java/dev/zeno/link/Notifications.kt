package dev.zeno.link

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.core.app.NotificationCompat

/**
 * Fixed texts by type only: never a title, id or workspace name, so they are safe on the lock screen. There is no
 * approve action, because approving needs the details in view.
 */
internal class Notifications(private val context: Context) {
  private val manager = context.getSystemService(NotificationManager::class.java)
  private var shownStatus = 0

  init {
    fun channel(id: String, name: Int, importance: Int, silent: Boolean = false) = NotificationChannel(id, context.getString(name), importance).apply {
      if (silent) {
        setSound(null, null)
        setShowBadge(false)
      } else enableVibration(true)
    }
    manager.createNotificationChannels(listOf(
      channel(STATUS, R.string.zeno_channel_status, NotificationManager.IMPORTANCE_LOW, silent = true),
      channel(NEEDS_YOU, R.string.zeno_channel_needs_you, NotificationManager.IMPORTANCE_HIGH),
      channel(UPDATES, R.string.zeno_channel_updates, NotificationManager.IMPORTANCE_DEFAULT),
    ))
  }

  val allowed get() = manager.areNotificationsEnabled() && manager.getNotificationChannel(NEEDS_YOU)?.importance != NotificationManager.IMPORTANCE_NONE

  fun status(text: Int): Notification = base(STATUS, text)
    .setOngoing(true)
    .setShowWhen(false)
    .setCategory(NotificationCompat.CATEGORY_STATUS)
    .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
    .setContentIntent(openApp(null))
    .build()

  /** Of the running service. Only on a change: posting again would bring back a notice the owner swiped away. */
  fun updateStatus(text: Int, force: Boolean) {
    if (text == shownStatus && !force) return
    shownStatus = text
    manager.notify(STATUS_ID, status(text))
  }

  /** Without a running service nothing else would say that alerts are late. */
  fun standInStatus(text: Int) {
    shownStatus = 0
    if (text == R.string.zeno_status_offline) manager.notify(STATUS_ID, status(text)) else manager.cancel(STATUS_ID)
  }

  fun alert(event: Incoming.Alert) {
    val (channel, text) = when (event.attention.type) {
      AttentionType.SESSION_PROPOSAL -> NEEDS_YOU to R.string.zeno_alert_session_proposal
      AttentionType.AUTO_WAITING -> NEEDS_YOU to R.string.zeno_alert_auto_waiting
      AttentionType.CHAT_PERMISSION -> NEEDS_YOU to R.string.zeno_alert_chat_permission
      AttentionType.SESSION_FINISHED -> UPDATES to R.string.zeno_alert_session_finished
      AttentionType.TASK_GROUP_DONE -> UPDATES to R.string.zeno_alert_task_group_done
      AttentionType.CHAT_REPLY -> UPDATES to R.string.zeno_alert_chat_reply
      AttentionType.REMINDER_DUE -> UPDATES to R.string.zeno_alert_reminder_due
      AttentionType.RESOLVED -> return
    }
    val tag = event.attention.refId
    // The same event again stays silent; a new event for an item that is still showing alerts like any other.
    val again = manager.activeNotifications.any { it.id == ALERT_ID && it.tag == tag && it.notification.extras.getString(EVENT) == event.cursor }
    val builder = base(channel, text)
      .setOnlyAlertOnce(again)
      .setAutoCancel(true)
      .setContentIntent(openApp(event.attention))
      .addExtras(Bundle().apply { putString(EVENT, event.cursor) })
    if (event.sentAt > 0) builder.setWhen(event.sentAt).setShowWhen(true)
    manager.notify(tag, ALERT_ID, builder.build())
  }

  fun cancelAlert(refId: String) = manager.cancel(refId, ALERT_ID)

  /** Events were missed for good, which is no reason to sound: the list in the app is complete. */
  fun reset() = manager.notify(RESET_ID, base(UPDATES, R.string.zeno_alert_reset).setSilent(true).setAutoCancel(true).setContentIntent(openApp(null)).build())
  fun clearReset() = manager.cancel(RESET_ID)

  fun revoked() = manager.notify(REVOKED_ID, base(NEEDS_YOU, R.string.zeno_alert_revoked).setOnlyAlertOnce(true).setAutoCancel(true).setContentIntent(openApp(null)).build())

  fun clearAlerts() {
    manager.activeNotifications.filter { it.id != STATUS_ID }.forEach { manager.cancel(it.tag, it.id) }
  }
  fun clearAll() {
    shownStatus = 0
    manager.cancelAll()
  }

  private fun base(channel: String, text: Int) = NotificationCompat.Builder(context, channel)
    .setSmallIcon(R.drawable.zeno_link_status)
    .setColor(ICON_RED)
    .setContentTitle(context.getString(text))
    .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)

  private fun openApp(attention: Attention?): PendingIntent? {
    val main = context.packageManager.getLaunchIntentForPackage(context.packageName)?.component ?: return null
    val intent = Intent(OpenedIntent.ACTION).setComponent(main).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
    if (attention != null) OpenedIntent.put(intent, attention)
    return PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  }

  companion object {
    const val STATUS_ID = 1
    /** The ground of the app's own icon. */
    private const val ICON_RED = 0xFFEF4023.toInt()
    private const val ALERT_ID = 2
    private const val RESET_ID = 3
    private const val REVOKED_ID = 4
    private const val STATUS = "zeno_status"
    private const val NEEDS_YOU = "zeno_needs_you"
    private const val UPDATES = "zeno_updates"
    private const val EVENT = "zeno.event"
  }
}

/** The item a tapped notification stands for, carried by the intent that opens the app. */
internal object OpenedIntent {
  const val ACTION = "dev.zeno.link.OPEN"
  private const val TYPE = "zeno.type"
  private const val DOMAIN = "zeno.domain"
  private const val REF = "zeno.ref"
  private const val SESSION = "zeno.session"

  fun put(intent: Intent, attention: Attention) {
    // Extras do not tell pending intents apart, the identifier does.
    intent.identifier = attention.refId
    intent.putExtra(TYPE, attention.type.wire).putExtra(DOMAIN, attention.domain).putExtra(REF, attention.refId).putExtra(SESSION, attention.sessionId)
  }

  /** Once per tap: the activity keeps its intent, and "recent apps" starts it with the same one again. */
  fun take(intent: Intent?): Attention? {
    if (intent?.action != ACTION || intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return null
    val type = AttentionType.of(intent.getStringExtra(TYPE)) ?: return null
    val refId = intent.getStringExtra(REF) ?: return null
    val attention = Attention(type, intent.getStringExtra(DOMAIN).orEmpty(), refId, intent.getStringExtra(SESSION))
    listOf(TYPE, DOMAIN, REF, SESSION).forEach(intent::removeExtra)
    return attention
  }
}
