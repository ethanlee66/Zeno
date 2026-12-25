package dev.zeno.link

import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Handler
import android.os.IBinder
import android.os.Looper

/** Keeps the process alive and in the foreground class while [Link] holds the connection; it has no logic of its own. */
class AttentionService : Service() {
  override fun onBind(intent: Intent?): IBinder? = null

  override fun onCreate() {
    super.onCreate()
    instance = this
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    val link = Link.get(this)
    // Always first, also when it stops right after: Android ends the app if a start is not followed by this call.
    try {
      startForeground(Notifications.STATUS_ID, link.statusNotification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
    } catch (_: IllegalStateException) {
      // Restarted by the system in the background, which it may refuse. The periodic check tries again.
      return giveUp()
    } catch (_: SecurityException) {
      return giveUp()
    }
    if (!link.isPaired) return giveUp()
    running = true
    link.serviceStarted()
    return START_STICKY
  }

  override fun onDestroy() {
    running = false
    if (instance === this) instance = null
    Link.get(this).serviceStopped()
    super.onDestroy()
  }

  private fun giveUp(): Int {
    stopForeground(STOP_FOREGROUND_REMOVE)
    stopSelf()
    return START_NOT_STICKY
  }

  companion object {
    /** In the foreground, in this process. */
    @Volatile internal var running = false
      private set
    private var instance: AttentionService? = null

    /** False when the system refuses a start from the background. */
    internal fun start(context: Context): Boolean = try {
      context.startForegroundService(Intent(context, AttentionService::class.java)) != null
    } catch (_: IllegalStateException) {
      false // ForegroundServiceStartNotAllowedException
    } catch (_: SecurityException) { false }

    /** Not `Context.stopService`: that crashes the app when a start is still on its way. Such a start ends itself. */
    internal fun stop() {
      Handler(Looper.getMainLooper()).post { instance?.let { if (!Link.get(it).isPaired) it.giveUp() } }
    }
  }
}
