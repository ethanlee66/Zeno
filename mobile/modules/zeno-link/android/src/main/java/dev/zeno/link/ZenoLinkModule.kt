package dev.zeno.link

import android.Manifest
import android.content.Context
import android.net.Uri
import expo.modules.interfaces.permissions.PermissionsResponse
import expo.modules.interfaces.permissions.PermissionsStatus
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.functions.Coroutine
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import kotlin.coroutines.resume
import kotlinx.coroutines.suspendCancellableCoroutine

/** The JS side of [Link]; the contract is `src/ZenoLink.ts`. */
class ZenoLinkModule : Module() {
  private val context: Context get() = appContext.reactContext?.applicationContext ?: throw Exceptions.ReactContextLost()
  private val screen: Context get() = appContext.currentActivity ?: context
  private val link get() = Link.get(context)
  private val listener: (LinkEvent) -> Unit = { event ->
    when (event) {
      is LinkEvent.State -> sendEvent("state", event.state.toJs())
      is LinkEvent.Arrived -> sendEvent("attention", event.attention.toJs())
      LinkEvent.Reset -> sendEvent("reset", emptyMap())
      LinkEvent.Opened -> sendEvent("opened", emptyMap())
      is LinkEvent.Stream -> sendEvent("stream", event.fields)
    }
  }

  private val backSwipe = BackSwipe { phase, progress -> sendEvent("back", mapOf("phase" to phase, "progress" to progress.toDouble())) }

  override fun definition() = ModuleDefinition {
    Name("ZenoLink")
    Events("state", "attention", "reset", "opened", "stream", "back")

    OnCreate { link.listeners += listener }
    OnDestroy {
      backSwipe.detach()
      Link.current?.let {
        it.listeners -= listener
        it.jsStopped()
      }
    }
    OnActivityEntersForeground {
      link.appOpened()
      appContext.currentActivity?.let {
        backSwipe.attach(it)
        PhoneUi.fastest(it)
      }
    }

    AsyncFunction("pair") Coroutine { uri: String, deviceName: String -> link.pair(uri, deviceName).toJs() }
    AsyncFunction("unpair") Coroutine { -> link.unpair() }
    Function("getState") { link.state.toJs() }
    Function("reconnect") { link.reconnect() }
    AsyncFunction("request") Coroutine { method: String, path: String, body: String?, timeoutMs: Double, sendId: String? ->
      link.request(method, path, body, timeoutMs.toLong(), sendId).toJs()
    }
    AsyncFunction("upload") Coroutine { path: String, fileUri: String, timeoutMs: Double -> link.upload(path, fileUri, timeoutMs.toLong()).toJs() }
    AsyncFunction("fetchFile") Coroutine { path: String, timeoutMs: Double -> link.fetchFile(path, timeoutMs.toLong()) }
    AsyncFunction("openFile") Coroutine { fileUri: String, name: String -> SharedFiles.view(screen, link.shareFile(fileUri, name)) }
    AsyncFunction("shareFile") Coroutine { fileUri: String, name: String -> SharedFiles.send(screen, link.shareFile(fileUri, name)) }
    AsyncFunction("shrinkImage") Coroutine { fileUri: String, maxEdge: Int ->
      link.shrinkImage(fileUri, maxEdge).let { mapOf("uri" to Uri.fromFile(it).toString(), "size" to it.length().toDouble()) }
    }
    Function("openStream") { id: String, path: String, body: String, sendId: String? -> link.openChat(id, path, body, sendId) }
    Function("closeStream") { id: String -> link.closeChat(id) }
    Function("setVisible") { refId: String? -> link.setVisible(refId) }
    AsyncFunction("getDeliveries") Coroutine { -> link.deliveries().map { it.toJs() } }
    AsyncFunction("clearDeliveries") Coroutine { -> link.clearDeliveries() }

    Function("getHealth") {
      mapOf(
        "notificationsAllowed" to link.notificationsAllowed,
        "batteryUnrestricted" to PhoneSettings.batteryUnrestricted(context),
        "serviceRunning" to AttentionService.running,
        "lastCheckAt" to link.lastCheckAt?.toDouble(),
      )
    }
    AsyncFunction("requestNotifications") Coroutine { ->
      askForNotifications()
      link.showStatus()
      link.notificationsAllowed
    }
    Function("openBatterySettings") { PhoneSettings.openBattery(screen) }
    Function("openAutostartSettings") { PhoneSettings.openAutostart(screen) }
    Function("takeOpenedAttention") { link.takeOpened()?.toJs() }
    Function("getLogo") { PhoneUi.logo(context) }
    Function("rememberLogo") { logo: String -> PhoneUi.rememberLogo(context, logo) }
    Function("getSpread") { page: String -> PhoneUi.spread(context, page) }
    Function("rememberSpread") { page: String, spread: Boolean -> PhoneUi.rememberSpread(context, page, spread) }
    Function("getLockAfter") { PhoneUi.lockAfter(context) }
    Function("rememberLockAfter") { after: String -> PhoneUi.rememberLockAfter(context, after) }
    Function("getHiddenAt") { PhoneUi.hiddenAt(context)?.toDouble() }
    Function("rememberHiddenAt") { at: Double? -> PhoneUi.rememberHiddenAt(context, at?.toLong()) }
    Function("getDismissedHandoffs") { PhoneUi.dismissedHandoffs(context) }
    Function("rememberDismissedHandoffs") { entries: Map<String, String> -> PhoneUi.rememberDismissedHandoffs(context, entries) }
    Function("getPinnedItems") { PhoneUi.pinnedItems(context) }
    Function("rememberPinnedItems") { entries: Map<String, String> -> PhoneUi.rememberPinnedItems(context, entries) }
    Function("haptic") { kind: String -> appContext.currentActivity?.let { PhoneUi.haptic(it, kind) } }
    Function("followBack") { on: Boolean -> backSwipe.follow(on) }
    Function("copyText") { text: String -> PhoneUi.copy(context, text) }

    View(ZenoHtmlView::class) {
      Events("onHeight", "onPickReply", "onOpenLink")
      Prop("document") { view: ZenoHtmlView, document: String ->
        view.setDocument(document)
      }
      OnViewDestroys { view: ZenoHtmlView -> view.destroy() }
    }
  }

  private fun Reply.toJs() = mapOf("status" to status, "body" to body)

  private suspend fun askForNotifications(): Boolean {
    val permissions = appContext.permissions ?: throw Exceptions.PermissionsModuleNotFound()
    return suspendCancellableCoroutine { waiting ->
      permissions.askForPermissions({ answers: Map<String, PermissionsResponse> ->
        waiting.resume(answers.values.all { it.status == PermissionsStatus.GRANTED })
      }, Manifest.permission.POST_NOTIFICATIONS)
    }
  }
}
