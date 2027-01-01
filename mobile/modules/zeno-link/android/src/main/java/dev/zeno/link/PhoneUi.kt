package dev.zeno.link

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.view.HapticFeedbackConstants
import androidx.core.content.edit
import org.json.JSONObject

/** Small things of the screen that JS cannot do itself. Kept apart from [LinkStore]: they outlive a pairing. */
internal object PhoneUi {
  private const val LOGO = "logo"
  private const val SPREAD = "spread"
  private const val SPREAD_TODO = "spread_todo"
  private const val LOCK_AFTER = "lock_after"
  private const val HIDDEN_AT = "hidden_at"
  private const val DISMISSED = "dismissed_handoffs"
  private const val MAX_DISMISSED = 200
  private const val PINNED = "pinned_items"
  private const val MAX_PINNED = 100
  private fun prefs(context: Context) = context.getSharedPreferences("zeno_ui", Context.MODE_PRIVATE)

  /** The logo last seen on the computer, so the app opens with it and its colour before there is a connection. */
  fun logo(context: Context): String? = prefs(context).getString(LOGO, null)
  fun rememberLogo(context: Context, logo: String) = prefs(context).edit { putString(LOGO, logo) }

  /** Whether conversations, or to-dos, take the whole unfolded screen, as the owner last left them. */
  fun spread(context: Context, page: String): Boolean = prefs(context).getBoolean(spreadKey(page), false)
  fun rememberSpread(context: Context, page: String, spread: Boolean) =
    prefs(context).edit { putBoolean(spreadKey(page), spread) }
  private fun spreadKey(page: String) = if (page == "todo") SPREAD_TODO else SPREAD

  /** After how long away the app asks for the fingerprint again; null until the owner chose. JS knows the values. */
  fun lockAfter(context: Context): String? = prefs(context).getString(LOCK_AFTER, null)
  fun rememberLockAfter(context: Context, after: String) = prefs(context).edit { putString(LOCK_AFTER, after) }

  /** When the unlocked app was last left; null while it is locked. */
  fun hiddenAt(context: Context): Long? = prefs(context).getLong(HIDDEN_AT, -1).takeIf { it >= 0 }
  fun rememberHiddenAt(context: Context, at: Long?) =
    prefs(context).edit { if (at == null) remove(HIDDEN_AT) else putLong(HIDDEN_AT, at) }

  /** To-do handoffs dismissed back to the regular list: stores only `domain:id -> taskId:finishedAt`, never titles or text. */
  fun dismissedHandoffs(context: Context): Map<String, String> {
    val raw = prefs(context).getString(DISMISSED, null) ?: return emptyMap()
    return try {
      val json = JSONObject(raw)
      buildMap {
        val keys = json.keys()
        while (keys.hasNext()) {
          val k = keys.next()
          val v = json.optString(k, "")
          if (k.isNotEmpty() && v.isNotEmpty()) put(k, v)
        }
      }
    } catch (_: Exception) {
      emptyMap()
    }
  }

  fun rememberDismissedHandoffs(context: Context, entries: Map<String, String>) {
    val trimmed = entries.entries.toList().takeLast(MAX_DISMISSED)
    val json = JSONObject()
    for ((k, v) in trimmed) {
      if (k.isNotEmpty() && v.isNotEmpty()) json.put(k, v)
    }
    prefs(context).edit { putString(DISMISSED, json.toString()) }
  }

  /** Home items pinned locally on this phone: stores only `itemKey -> pinnedAtMs`, never titles or text. */
  fun pinnedItems(context: Context): Map<String, String> {
    val raw = prefs(context).getString(PINNED, null) ?: return emptyMap()
    return try {
      val json = JSONObject(raw)
      buildMap {
        val keys = json.keys()
        while (keys.hasNext()) {
          val k = keys.next()
          val v = json.optString(k, "")
          if (k.isNotEmpty() && v.isNotEmpty()) put(k, v)
        }
      }
    } catch (_: Exception) {
      emptyMap()
    }
  }

  fun rememberPinnedItems(context: Context, entries: Map<String, String>) {
    val trimmed = entries.entries
      .filter { (k, v) -> k.isNotEmpty() && v.isNotEmpty() }
      .sortedBy { (_, v) -> v.toLongOrNull() ?: 0L }
      .takeLast(MAX_PINNED)
    val json = JSONObject()
    for ((k, v) in trimmed) {
      json.put(k, v)
    }
    prefs(context).edit { putString(PINNED, json.toString()) }
  }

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
