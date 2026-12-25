package dev.zeno.link

import android.annotation.SuppressLint
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.PowerManager
import android.provider.Settings

/** Opens the system pages that decide whether the phone lets the link live. */
internal object PhoneSettings {
  /** Auto-launch pages of ColorOS versions, newest first. None is documented and some refuse other apps, so each is only tried. */
  private val AUTOSTART = listOf(
    ComponentName("com.oplus.battery", "com.oplus.startupapp.view.StartupAppListActivity"),
    ComponentName("com.oplus.safecenter", "com.oplus.safecenter.startupapp.view.StartupAppListActivity"),
    ComponentName("com.oplus.safecenter", "com.oplus.safecenter.permission.startup.StartupAppListActivity"),
    ComponentName("com.coloros.safecenter", "com.coloros.safecenter.startupapp.StartupAppListActivity"),
    ComponentName("com.coloros.safecenter", "com.coloros.safecenter.permission.startup.StartupAppListActivity"),
    ComponentName("com.oppo.safe", "com.oppo.safe.permission.startup.StartupAppListActivity"),
  )

  fun batteryUnrestricted(context: Context) = context.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName)

  // Play policy only; this app is not distributed.
  @SuppressLint("BatteryLife")
  fun openBattery(context: Context) {
    // The request does nothing once granted; then the details page is the one with the switch.
    val asked = !batteryUnrestricted(context) && open(context, Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, self(context)))
    if (!asked) openDetails(context)
  }

  fun openAutostart(context: Context) {
    if (AUTOSTART.none { open(context, Intent().setComponent(it)) }) openDetails(context)
  }

  private fun openDetails(context: Context) = open(context, Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, self(context)))
  private fun self(context: Context): Uri = Uri.fromParts("package", context.packageName, null)

  private fun open(context: Context, intent: Intent): Boolean = try {
    context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    true
  } catch (_: RuntimeException) { false } // not there, not exported, or refused
}
