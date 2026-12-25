package dev.zeno.link

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.view.HapticFeedbackConstants
import androidx.core.content.edit

/** Small things of the screen that JS cannot do itself. Kept apart from [LinkStore]: they outlive a pairing. */
internal object PhoneUi {
  private const val ACCENT = "accent"
  private const val SPREAD = "spread"
  private const val SPREAD_TODO = "spread_todo"
  private fun prefs(context: Context) = context.getSharedPreferences("zeno_ui", Context.MODE_PRIVATE)

  /** The accent last seen on the computer, so the app opens in it before there is a connection. */
  fun accent(context: Context): String? = prefs(context).getString(ACCENT, null)
  fun rememberAccent(context: Context, accent: String) = prefs(context).edit { putString(ACCENT, accent) }

  /** Whether conversations, or to-dos, take the whole unfolded screen, as the owner last left them. */
  fun spread(context: Context, page: String): Boolean = prefs(context).getBoolean(spreadKey(page), false)
  fun rememberSpread(context: Context, page: String, spread: Boolean) =
    prefs(context).edit { putBoolean(spreadKey(page), spread) }
  private fun spreadKey(page: String) = if (page == "todo") SPREAD_TODO else SPREAD

  /** Follows the phone's own setting for touch feedback and needs no permission. */
  fun haptic(activity: Activity, kind: String) {
    val fine = Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE
    val effect = when (kind) {
      "success" -> HapticFeedbackConstants.CONFIRM
      "failure" -> HapticFeedbackConstants.REJECT
      "hold" -> HapticFeedbackConstants.LONG_PRESS
      "step" -> if (fine) HapticFeedbackConstants.SEGMENT_TICK else HapticFeedbackConstants.CLOCK_TICK
      "edge" -> if (fine) HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE else HapticFeedbackConstants.CONTEXT_CLICK
      else -> HapticFeedbackConstants.CONTEXT_CLICK
    }
    activity.runOnUiThread { activity.window.decorView.performHapticFeedback(effect) }
  }

  /** Some phones run apps they do not know at 60 Hz. Asks for the fastest mode of the resolution in use. */
  fun fastest(activity: Activity) = activity.runOnUiThread {
    val display = activity.display ?: return@runOnUiThread
    val now = display.mode
    val best = display.supportedModes
      .filter { it.physicalWidth == now.physicalWidth && it.physicalHeight == now.physicalHeight }
      .maxByOrNull { it.refreshRate } ?: return@runOnUiThread
    val window = activity.window
    if (window.attributes.preferredDisplayModeId == best.modeId) return@runOnUiThread
    window.attributes = window.attributes.apply { preferredDisplayModeId = best.modeId }
  }

  /** The phone itself shows that something was copied (Android 13+). */
  fun copy(context: Context, text: String) {
    context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Zeno", text))
  }
}
