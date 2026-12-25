package dev.zeno.link

import android.app.Activity
import android.content.Context
import android.view.HapticFeedbackConstants
import androidx.core.content.edit

/** Small things of the screen that JS cannot do itself. Kept apart from [LinkStore]: they outlive a pairing. */
internal object PhoneUi {
  private const val ACCENT = "accent"
  private fun prefs(context: Context) = context.getSharedPreferences("zeno_ui", Context.MODE_PRIVATE)

  /** The accent last seen on the computer, so the app opens in it before there is a connection. */
  fun accent(context: Context): String? = prefs(context).getString(ACCENT, null)
  fun rememberAccent(context: Context, accent: String) = prefs(context).edit { putString(ACCENT, accent) }

  /** Follows the phone's own setting for touch feedback and needs no permission. */
  fun haptic(activity: Activity, kind: String) {
    val effect = when (kind) {
      "success" -> HapticFeedbackConstants.CONFIRM
      "failure" -> HapticFeedbackConstants.REJECT
      else -> HapticFeedbackConstants.CONTEXT_CLICK
    }
    activity.runOnUiThread { activity.window.decorView.performHapticFeedback(effect) }
  }
}
