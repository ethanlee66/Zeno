package dev.zeno.link

import android.annotation.SuppressLint
import android.app.Notification
import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import java.io.File
import java.util.UUID
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.Executors
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.onTimeout
import kotlinx.coroutines.selects.select
import kotlinx.coroutines.withContext

/** `Connection` of the JS contract. */
internal enum class Connection { OFF, CONNECTING, ONLINE, OFFLINE, REVOKED }

internal class LinkState(val connection: Connection, val since: Long, private val paired: Paired?) {
  fun toJs(): Map<String, Any?> = mapOf(
    "connection" to connection.name.lowercase(),
    "since" to since.toDouble(),
    "host" to paired?.origin?.removePrefix("https://")?.substringBeforeLast(':'),
    "deviceName" to paired?.deviceName,
    "scopes" to paired?.scopes.orEmpty(),
  )
}

/** Told to the JS side while it runs. */
internal sealed interface LinkEvent {
  class State(val state: LinkState) : LinkEvent
  class Arrived(val attention: Attention) : LinkEvent
  data object Reset : LinkEvent
  data object Opened : LinkEvent
  class Stream(val fields: Map<String, Any?>) : LinkEvent
}

/**
 * The phone's link to its computer, one per process. Everything that changes state runs on one thread (`lane`):
 * service, network, alarm and JS calls only post to it. A cancelled task never resumes there, so after `unpair` nothing
 * of the old pairing can show, save or send.
 */
@OptIn(ExperimentalCoroutinesApi::class)
internal class Link private constructor(private val app: Context) {
  private val lane = Executors.newSingleThreadExecutor { Thread(it, "zeno-link") }.asCoroutineDispatcher()
  // The class name only: a message could quote data.
  private val owner = CoroutineScope(SupervisorJob() + lane + CoroutineExceptionHandler { _, e -> Log.w(TAG, "task failed: ${e.javaClass.name}") })
  private val store = LinkStore(app)
  private val http = LinkHttp()
  private val files = LinkFiles(File(app.cacheDir, "zeno_link"))
  private val chats = ChatStreams({ emit(LinkEvent.Stream(it)) }, { refused -> owner.launch { revoke(refused) } })
  private val notifications = Notifications(app)
  private val connectivity = app.getSystemService(ConnectivityManager::class.java)
  private val power = app.getSystemService(PowerManager::class.java)
  private val eventLock = wakeLock("event")

  val listeners = CopyOnWriteArraySet<(LinkEvent) -> Unit>()

  @Volatile private var paired: Paired? = store.load()
  @Volatile var state = LinkState(
    when { paired == null -> Connection.OFF; store.revoked -> Connection.REVOKED; else -> Connection.CONNECTING },
    System.currentTimeMillis(), paired,
  )
    private set

  /** The notification tapped last, until JS takes it. */
  private var opened: Attention? = null

  // Below: `lane` only.
  private var connection: Job? = null
  /** The stream of the current attempt, null between attempts. */
  private var stream: EventStream? = null
  private var pairings = 0
  private var watching = false
  private var network: Network? = null
  private var validated = false
  private var visible: String? = null

  val isPaired get() = paired != null
  val notificationsAllowed get() = notifications.allowed
  val lastCheckAt get() = store.lastCheckAt.takeIf { it > 0 }
  private val active get() = paired != null && state.connection != Connection.REVOKED

  suspend fun pair(uri: String, deviceName: String): LinkState {
    val target = PairUri.parse(uri) ?: throw LinkException(LinkError.BAD_CODE)
    val mine = withContext(lane) { ++pairings }
    val reply = http.pair(target.origin, target.secret, deviceName)
    classifyPairReply(reply)?.let { throw LinkException(it) }
    val device = reply.json!!.getJSONObject("device")
    val token = reply.json!!.getString("token")
    val scopes = device.optJSONArray("scopes")
    val new = Paired(target.origin, token, device.optString("name", deviceName), List(scopes?.length() ?: 0) { scopes!!.optString(it) })
    return withContext(lane) {
      // Unpaired, or another code scanned, while this one was under way.
      if (mine != pairings) throw LinkException(LinkError.FAILED)
      disconnect()
      http.cancelRequests()
      try { store.replace(new) } catch (_: Exception) { throw LinkException(LinkError.FAILED) }
      paired = new
      chats.endAll()
      files.wipe()
      http.forgetReplies()
      store.downSince = System.currentTimeMillis()
      notifications.clearAlerts()
      become(Connection.CONNECTING)
      ensure(mayCatchUp = false)
      state
    }
  }

  suspend fun unpair() = withContext(lane) {
    pairings++
    disconnect()
    http.cancelRequests()
    paired = null
    chats.endAll()
    files.wipe()
    http.forgetReplies()
    store.wipe()
    opened(null)
    CheckAlarm.cancel(app)
    become(Connection.OFF)
    AttentionService.stop()
    notifications.clearAll()
  }

  suspend fun request(method: String, path: String, body: String?, timeoutMs: Long, sendId: String?): Reply =
    ask { http.request(it, method, path, body, timeoutMs.coerceIn(1_000, 120_000), sendId) }

  suspend fun upload(path: String, uri: String, timeoutMs: Long): Reply = ask { asked ->
    withTemporary(asked) { spare ->
      PickedFile.read(app, uri, LinkHttp.MAX_FILE, spare) { length, input -> http.upload(asked, path, length, input, timeoutMs.coerceIn(1_000, 600_000)) }
    }
  }

  /** The `file://` address of a file on the computer, from the cache if it is there. Only attachments never change; a task can write a deliverable again. */
  suspend fun fetchFile(path: String, timeoutMs: Long): String {
    var file = withContext(lane) { if (active && LinkHttp.isAttachment(path)) files.cached(path) else null }
    if (file == null) ask { asked ->
      withTemporary(asked) { temporary ->
        http.download(asked, path, temporary, timeoutMs.coerceIn(1_000, 120_000)).also {
          // On `lane`, like the wiping: nothing of an ended pairing is put back.
          if (it.status == 200) file = withContext(lane) { if (paired === asked && active) files.keep(temporary, path) else null }
        }
      }
    }
    return Uri.fromFile(file ?: throw LinkException(if (active) LinkError.FAILED else LinkError.NOT_PAIRED)).toString()
  }

  /** A smaller JPEG copy of a picture on the phone, in the cache. */
  suspend fun shrinkImage(uri: String, maxEdge: Int): File {
    val asked = paired?.takeIf { active } ?: throw LinkException(LinkError.NOT_PAIRED)
    return withTemporary(asked) { temporary ->
      Pictures.shrink(app, uri, maxEdge, temporary)
      withContext(lane) {
        if (paired !== asked || !active) throw LinkException(LinkError.NOT_PAIRED)
        files.keep(temporary, "shrunk/${UUID.randomUUID()}")
      }
    }
  }

  /** The copy for other apps of a file that [fetchFile] returned. */
  suspend fun shareFile(uri: String, name: String): File {
    val asked = paired
    val copy = withContext(Dispatchers.IO) {
      val file = Uri.parse(uri).takeIf { it.scheme == "file" }?.let { files.own(it.path) } ?: throw LinkException(LinkError.FAILED)
      files.share(file, name)
    }
    withContext(lane) {
      if (paired === asked && active) return@withContext
      copy.delete()
      throw LinkException(LinkError.NOT_PAIRED)
    }
    return copy
  }

  private suspend fun <T> withTemporary(asked: Paired, use: suspend (File) -> T): T {
    val file = withContext(lane) {
      if (paired !== asked || !active) throw LinkException(LinkError.NOT_PAIRED)
      files.temporary()
    }
    return withContext(Dispatchers.IO) { try { use(file) } finally { file.delete() } }
  }

  fun openChat(id: String, path: String, body: String, sendId: String?) = chats.open(id) {
    paired?.takeIf { active }?.let { asked -> http.chat(asked, path, body, sendId)?.let { asked to it } }
  }
  fun closeChat(id: String) = chats.close(id)

  /** The JS side is gone, and with it what was on screen. */
  fun jsStopped() {
    chats.closeAll()
    setVisible(null)
  }

  /** One request with the token of the current pairing; every way to ask ends the pairing when Zeno refuses the token. */
  private suspend fun ask(send: suspend (Paired) -> Reply): Reply {
    val asked = paired?.takeIf { active } ?: throw LinkException(LinkError.NOT_PAIRED)
    val reply = try { send(asked) } catch (e: LinkException) {
      throw if (paired === asked) e else LinkException(LinkError.NOT_PAIRED)
    }
    if (reply.isRevoked) withContext(lane) { revoke(asked) }
    return reply
  }

  suspend fun deliveries() = withContext(lane) { store.deliveries() }
  suspend fun clearDeliveries() = withContext(lane) { store.clearDeliveries() }

  /** From the app: make sure the service runs and connects now instead of after the current wait. A live stream stays. */
  fun reconnect() { owner.launch { ensure(mayCatchUp = false) } }

  /** The app is in front: it shows what the quiet notice asks to look at. */
  fun appOpened() {
    owner.launch {
      notifications.clearReset()
      // Zeno may have replied, or the task ended, while the app was away.
      visible?.let(notifications::cancelAlert)
    }
    reconnect()
  }

  fun setVisible(refId: String?) {
    owner.launch {
      visible = refId
      refId?.let(notifications::cancelAlert)
    }
  }

  /** From an alarm or the system, usually with the app in the background. Returns when the short fallback is done too. */
  suspend fun check(periodic: Boolean) = withContext(lane) {
    if (periodic && store.hasPairing) store.lastCheckAt = System.currentTimeMillis()
    ensure(mayCatchUp = true)
  }

  fun opened(attention: Attention?) {
    synchronized(this) { opened = attention }
    if (attention != null) emit(LinkEvent.Opened)
  }
  fun takeOpened(): Attention? = synchronized(this) { opened.also { opened = null } }

  fun statusNotification(): Notification = notifications.status(statusText())
  /** After the permission was granted: what was posted before was dropped. */
  fun showStatus() { owner.launch { refreshStatus(force = true) } }

  fun serviceStarted() {
    owner.launch {
      if (!isPaired) return@launch
      refreshStatus(force = true)
      if (!active) return@launch
      CheckAlarm.schedule(app)
      watchNetwork()
      if (connection?.isActive != true) connect()
    }
  }

  fun serviceStopped() {
    owner.launch {
      if (AttentionService.running) return@launch
      unwatchNetwork()
      disconnect()
    }
  }

  // ---- lane only ----

  private suspend fun ensure(mayCatchUp: Boolean) {
    // The Keystore may have been unavailable when the process started.
    if (paired == null) store.load()?.let {
      paired = it
      become(if (store.revoked) Connection.REVOKED else Connection.CONNECTING)
    }
    if (state.connection == Connection.REVOKED || !store.hasPairing) return CheckAlarm.cancel(app)
    CheckAlarm.schedule(app)
    if (!active) return
    if (AttentionService.running) {
      watchNetwork()
      if (!alive()) connect()
      refreshStatus()
    } else if (!AttentionService.start(app) && mayCatchUp) catchUp()
  }

  /** Something arrived within the last minute, or the current attempt is younger than that. */
  private fun alive() = stream?.let { SystemClock.elapsedRealtime() - it.heardAt <= SILENCE_MS } == true

  private fun connect() {
    disconnect()
    val current = paired
    if (current != null && active) connection = owner.launch { keepConnected(current) }
  }

  private fun disconnect() {
    connection?.cancel()
    connection = null
    stream?.close()
    stream = null
    wentOffline()
  }

  private suspend fun keepConnected(paired: Paired) {
    val backoff = Backoff()
    while (true) {
      val start = SystemClock.elapsedRealtime()
      val end = follow(paired, once = false)
      wentOffline()
      if (end is Signal.Revoked) return revoke(paired)
      // A stream that breaks right away keeps the longer waits.
      if (SystemClock.elapsedRealtime() - start > STABLE_MS) backoff.reset()
      refreshStatus()
      delay(maxOf(backoff.next(), (end as? Signal.Refused)?.retryAfterMs ?: 0))
    }
  }

  /** The system does not let the service start from the background: fetch what was missed, then let the phone sleep. */
  private suspend fun catchUp() {
    val current = paired ?: return
    if (connection?.isActive == true) return
    val job = owner.launch {
      val end = follow(current, once = true)
      wentOffline()
      if (end is Signal.Revoked) revoke(current)
    }
    connection = job
    job.join()
    if (AttentionService.running) { if (connection === job) connect() } else notifications.standInStatus(statusText())
  }

  /** One connection from start to end. `once`: end it after the first batch, within about 8 s. */
  private suspend fun follow(paired: Paired, once: Boolean): Signal.End {
    // Bridges the time the phone would otherwise fall asleep in while connecting; an idle stream holds no lock.
    val lock = wakeLock("connect").apply { acquire(WAKE_MS) }
    val mine = http.events(paired, store.cursor) { eventLock.acquire(EVENT_WAKE_MS) }
    stream = mine
    try {
      // `select` and not `withTimeout`: that one can drop an event which arrives just as the time is up.
      val open = select<Signal> {
        mine.signals.onReceive { it }
        onTimeout(if (once) 12_000L else 30_000L) { Signal.Broken }
      }
      if (open is Signal.End) return open
      val serverTime = (open as? Signal.Open)?.serverTime
      wentOnline()

      // What was missed comes in one burst: collect it first, so an item settled meanwhile neither shows nor sounds.
      val window = if (once) QuietWindow(SystemClock.elapsedRealtime(), 1_500, 2_500) else QuietWindow(SystemClock.elapsedRealtime(), 700, 3_000)
      val burst = mutableListOf<SseFrame>()
      var end: Signal.End? = null
      while (end == null) {
        val left = window.left(SystemClock.elapsedRealtime())
        if (left <= 0) break
        val signal = select<Signal?> {
          mine.signals.onReceive { it }
          onTimeout(left) { null }
        }
        when (signal) {
          is Signal.Frame -> { burst += signal.frame; window.touch(SystemClock.elapsedRealtime()) }
          is Signal.End -> end = signal
          else -> {}
        }
      }
      handle(burst, liveFrom = serverTime ?: Long.MAX_VALUE)
      if (lock.isHeld) lock.release()
      if (end != null) return end
      if (once) return Signal.Broken
      while (true) {
        when (val signal = mine.signals.receive()) {
          is Signal.Frame -> handle(listOf(signal.frame), liveFrom = 0)
          is Signal.End -> return signal
          is Signal.Open -> {}
        }
      }
    } catch (e: CancellationException) {
      throw e
    } catch (e: RuntimeException) {
      // Not saved, so it comes again after reconnecting.
      Log.w(TAG, "event not handled: ${e.javaClass.name}")
      return Signal.Broken
    } finally {
      mine.close()
      if (stream === mine) stream = null
      if (lock.isHeld) lock.release()
    }
  }

  /** Shows first, saves after: if the process dies in between, the events come again and find their notifications. */
  private fun handle(frames: List<SseFrame>, liveFrom: Long) {
    val batch = frames.mapNotNull(Incoming::of)
    val cursor = batch.lastOrNull()?.cursor ?: return
    val settled = Settled.of(batch)
    val reset = batch.any { it is Incoming.Reset }
    settled.cancel.forEach(notifications::cancelAlert)
    val show = settled.show.filterNot { appInFront && it.attention.isShownIn(visible) }
    // Android drops what exceeds 50 notifications of an app; long before that, one hint says more.
    show.takeLast(MAX_SHOWN).forEach(notifications::alert)
    if ((reset && store.cursor != null) || show.size > MAX_SHOWN) notifications.reset()

    val now = System.currentTimeMillis()
    val alerts = batch.filterIsInstance<Incoming.Alert>()
    store.handled(cursor, alerts.map { Delivery(it.seq, it.attention.type.wire, it.sentAt, now, live = it.sentAt >= liveFrom) })
    if (reset) emit(LinkEvent.Reset)
    alerts.forEach { emit(LinkEvent.Arrived(it.attention)) }
  }

  private fun revoke(refused: Paired) {
    // A late answer to the token of an earlier pairing says nothing about this one.
    if (paired !== refused || !active) return
    store.revoked = true
    become(Connection.REVOKED)
    disconnect()
    chats.endAll()
    files.wipe()
    http.forgetReplies()
    CheckAlarm.cancel(app)
    notifications.revoked()
  }

  private fun wentOnline() {
    store.downSince = 0
    become(Connection.ONLINE)
  }

  private fun wentOffline() {
    if (!active) return
    if (store.downSince == 0L) store.downSince = System.currentTimeMillis()
    if (state.connection == Connection.ONLINE) become(Connection.OFFLINE)
  }

  private fun become(connection: Connection) {
    val since = if (connection == state.connection) state.since else System.currentTimeMillis()
    state = LinkState(connection, since, paired)
    refreshStatus()
    emit(LinkEvent.State(state))
  }

  private fun emit(event: LinkEvent) = listeners.forEach { it(event) }

  private fun statusText(): Int = when {
    state.connection == Connection.REVOKED -> R.string.zeno_status_revoked
    state.connection == Connection.ONLINE -> R.string.zeno_status_connected
    store.downSince.let { it > 0 && System.currentTimeMillis() - it > OFFLINE_AFTER_MS } -> R.string.zeno_status_offline
    else -> R.string.zeno_status_connecting
  }

  private fun refreshStatus(force: Boolean = false) {
    if (isPaired && AttentionService.running) notifications.updateStatus(statusText(), force)
  }

  private val networkWatcher = object : ConnectivityManager.NetworkCallback() {
    override fun onAvailable(network: Network) { owner.launch { networkSeen(network) } }
    override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
      val valid = capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
      owner.launch { networkChecked(network, valid) }
    }
  }

  private fun watchNetwork() {
    if (watching) return
    watching = true
    connectivity.registerDefaultNetworkCallback(networkWatcher)
  }

  private fun unwatchNetwork() {
    if (!watching) return
    watching = false
    network = null
    connectivity.unregisterNetworkCallback(networkWatcher)
  }

  private fun networkSeen(seen: Network) {
    if (!watching || seen == network) return
    val first = network == null
    network = seen
    validated = false
    http.forgetConnections()
    // The first report describes the network the running attempt already uses.
    if (!first || stream == null) connect()
  }

  private fun networkChecked(seen: Network, valid: Boolean) {
    if (!watching || seen != network || valid == validated) return
    validated = valid
    // An attempt that has just begun was made on this same network.
    val fresh = stream?.let { SystemClock.elapsedRealtime() - it.heardAt < 3_000 } == true
    if (valid && state.connection != Connection.ONLINE && !fresh) connect()
  }

  private fun wakeLock(name: String): PowerManager.WakeLock =
    power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "zeno:$name").apply { setReferenceCounted(false) }

  companion object {
    private const val TAG = "ZenoLink"
    private const val SILENCE_MS = 60_000L
    private const val STABLE_MS = 30_000L
    private const val WAKE_MS = 35_000L
    private const val EVENT_WAKE_MS = 5_000L
    private const val OFFLINE_AFTER_MS = 5 * 60_000L
    private const val MAX_SHOWN = 20

    /** Set by the activity: the module starts later and could miss that it is already in front. */
    @Volatile var appInFront = false

    // Holds the application context, which lives as long as the process.
    @SuppressLint("StaticFieldLeak")
    @Volatile var current: Link? = null
      private set

    fun get(context: Context): Link = current ?: synchronized(this) { current ?: Link(context.applicationContext).also { current = it } }

    /** Maps a `/api/remote/pair` HTTP reply to `null` (accepted) or a specific, secret-free error code. */
    fun classifyPairReply(reply: Reply): LinkError? {
      val device = reply.json?.optJSONObject("device")
      val token = reply.json?.optString("token").orEmpty()
      val errText = reply.json?.optString("error").orEmpty()
      return when {
        reply.status == 200 && device != null && LinkHttp.isToken(token) -> null
        reply.status == 401 && reply.code == "pairing_invalid" -> LinkError.PAIRING_INVALID
        reply.status == 403 && (reply.code == "forbidden_public" || errText.contains("public entry", ignoreCase = true)) ->
          LinkError.FORBIDDEN_PUBLIC
        reply.status == 403 && (reply.code == "forbidden_host" || errText.contains("forbidden host", ignoreCase = true)) ->
          LinkError.FORBIDDEN_HOST
        reply.status == 403 -> LinkError.FORBIDDEN
        reply.status == 404 -> LinkError.REMOTE_OFF
        reply.status == 429 -> LinkError.RATE_LIMITED
        reply.status == 502 || reply.status == 503 || reply.status == 504 -> LinkError.UNREACHABLE
        else -> LinkError.FAILED
      }
    }
  }
}
