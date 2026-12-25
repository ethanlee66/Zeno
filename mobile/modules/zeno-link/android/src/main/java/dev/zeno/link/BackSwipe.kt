package dev.zeno.link

import android.app.Activity
import android.os.Handler
import android.os.Looper
import androidx.activity.BackEventCompat
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import java.lang.ref.WeakReference

/**
 * Lets the screen follow the phone's back gesture while the finger is still down. It only tells how far the finger is:
 * going back itself stays with whoever handles a plain press of "back".
 */
internal class BackSwipe(private val tell: (phase: String, progress: Float) -> Unit) {
  private val main = Handler(Looper.getMainLooper())
  private var home: WeakReference<Activity>? = null
  private var wanted = false

  private val callback = object : OnBackPressedCallback(false) {
    override fun handleOnBackStarted(backEvent: BackEventCompat) = tell("start", 0f)
    override fun handleOnBackProgressed(backEvent: BackEventCompat) = tell("move", backEvent.progress)
    override fun handleOnBackCancelled() = tell("cancel", 0f)
    override fun handleOnBackPressed() {
      tell("commit", 1f)
      // Hands the press on to React Native, which is next in line.
      isEnabled = false
      (home?.get() as? ComponentActivity)?.onBackPressedDispatcher?.onBackPressed()
      isEnabled = wanted
    }
  }

  fun attach(activity: Activity) = main.post {
    if (home?.get() === activity) return@post
    callback.remove()
    home = WeakReference(activity)
    (activity as? ComponentActivity)?.onBackPressedDispatcher?.addCallback(callback)
  }

  /** Off where nothing can go back, so leaving the app keeps the phone's own animation. */
  fun follow(on: Boolean) = main.post {
    wanted = on
    callback.isEnabled = on
  }

  fun detach() = main.post { callback.remove(); home = null }
}
