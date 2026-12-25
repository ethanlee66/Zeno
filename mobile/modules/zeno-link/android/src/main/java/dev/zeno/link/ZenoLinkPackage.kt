package dev.zeno.link

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import expo.modules.core.interfaces.Package
import expo.modules.core.interfaces.ReactActivityLifecycleListener

/** Found by Expo autolinking through its file name; hooks into the activity before JS is up. */
class ZenoLinkPackage : Package {
  override fun createReactActivityLifecycleListeners(activityContext: Context): List<ReactActivityLifecycleListener> = listOf(object : ReactActivityLifecycleListener {
    override fun onCreate(activity: Activity, savedInstanceState: Bundle?) {
      // Task contents stay out of the "recent apps" preview.
      activity.setRecentsScreenshotEnabled(false)
      open(activity.intent)
    }

    override fun onNewIntent(intent: Intent): Boolean {
      open(intent)
      return false
    }

    override fun onResume(activity: Activity) { Link.appInFront = true }
    override fun onPause(activity: Activity) { Link.appInFront = false }

    private fun open(intent: Intent?) { OpenedIntent.take(intent)?.let { Link.get(activityContext).opened(it) } }
  })
}
