package dev.zeno.link

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.PowerManager
import android.os.SystemClock
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

/** After boot, after an app update, and every 15 minutes: see that the service runs and its connection is alive. */
class LinkReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    val periodic = intent.action == CheckAlarm.ACTION
    if (!periodic && intent.action != Intent.ACTION_BOOT_COMPLETED && intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
    val pending = goAsync()
    val lock = context.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "zeno:check")
    lock.acquire(15_000)
    CoroutineScope(Dispatchers.Default).launch {
      try {
        Link.get(context).check(periodic)
      } finally {
        pending.finish()
        if (lock.isHeld) lock.release()
      }
    }
  }
}

/** Inexact on purpose (no exact-alarm permission); it also fires in Doze, about every 15 minutes at best. */
internal object CheckAlarm {
  const val ACTION = "dev.zeno.link.CHECK"
  private const val EVERY_MS = 15 * 60_000L

  fun schedule(context: Context) = alarms(context).setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, SystemClock.elapsedRealtime() + EVERY_MS, intent(context))
  fun cancel(context: Context) = alarms(context).cancel(intent(context))

  private fun alarms(context: Context) = context.getSystemService(AlarmManager::class.java)
  private fun intent(context: Context) =
    PendingIntent.getBroadcast(context, 0, Intent(context, LinkReceiver::class.java).setAction(ACTION), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
}
