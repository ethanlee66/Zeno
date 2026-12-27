package dev.zeno.link

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.core.content.edit
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import org.json.JSONArray
import org.json.JSONException

/** The paired computer, with at least one way to it. Not a data class: `toString` would print the token. */
internal class Paired(val origin: String?, val tunnel: String?, val lan: Lan?, val token: String, val deviceName: String, val scopes: List<String>) {
  /** The ways that work from anywhere, `first` leading if it is one of them. */
  fun outside(first: Channel?): List<Channel> =
    listOfNotNull(Channel.REMOTE.takeIf { origin != null }, Channel.TUNNEL.takeIf { tunnel != null }).sortedBy { it != first }

  fun way(channel: Channel): Way = when (channel) {
    Channel.LAN -> lan!!.let { Way(it.origin, it.pin) }
    Channel.REMOTE -> Way(origin!!, null)
    Channel.TUNNEL -> Way(tunnel!!, null)
  }
}

internal data class Delivery(val seq: Long, val type: String, val sentAt: Long, val receivedAt: Long, val live: Boolean) {
  fun toJs(): Map<String, Any?> =
    mapOf("seq" to seq.toDouble(), "type" to type, "sentAt" to sentAt.toDouble(), "receivedAt" to receivedAt.toDouble(), "via" to if (live) "live" else "catchup")
}

/** App-private storage. The token is encrypted with a key that never leaves the Android Keystore; the rest is no secret. */
internal class LinkStore(context: Context) {
  private val prefs = context.getSharedPreferences("zeno_link", Context.MODE_PRIVATE)

  /** A pairing is stored, readable or not. */
  val hasPairing get() = prefs.contains(TOKEN)
  val cursor get() = prefs.getString(CURSOR, null)
  var revoked by Flag(REVOKED)
  /** Epoch ms since when there is no connection, 0 while there is one. Survives a restart of the process. */
  var downSince by Time(DOWN_SINCE)
  var lastCheckAt by Time(LAST_CHECK)

  /** Null without a pairing, and when the key is lost. The stored data stays: a Keystore that is only busy works next time. */
  fun load(): Paired? {
    val sealed = prefs.getString(TOKEN, null) ?: return null
    val origin = prefs.getString(ORIGIN, null)
    val tunnel = prefs.getString(TUNNEL, null)
    val lan = prefs.getString(LAN_ORIGIN, null)?.let { Lan(it, prefs.getString(LAN_PIN, null) ?: return null, prefs.getString(LAN_NAME, null)) }
    if (origin == null && tunnel == null && lan == null) return null
    val token = try { open(sealed, bound(origin, tunnel, lan)) } catch (_: Exception) { return null }
    return Paired(origin, tunnel, lan, token, prefs.getString(DEVICE, "").orEmpty(), prefs.getString(SCOPES, "").orEmpty().split(',').filter { it.isNotEmpty() })
  }

  /** Replaces whatever was paired before, including its cursor and delivery log. */
  fun replace(paired: Paired) {
    val sealed = seal(paired.token, bound(paired.origin, paired.tunnel, paired.lan))
    prefs.edit(commit = true) {
      clear()
      putString(ORIGIN, paired.origin)
      putString(TUNNEL, paired.tunnel)
      putString(LAN_ORIGIN, paired.lan?.origin)
      putString(LAN_PIN, paired.lan?.pin)
      putString(LAN_NAME, paired.lan?.name)
      putString(TOKEN, sealed)
      putString(DEVICE, paired.deviceName)
      putString(SCOPES, paired.scopes.joinToString(","))
    }
  }

  /** The computer has a new address in the LAN. */
  fun lanMoved(origin: String) = prefs.edit(commit = true) { putString(LAN_ORIGIN, origin) }

  fun wipe() {
    prefs.edit(commit = true) { clear() }
    try { keystore().deleteEntry(KEY) } catch (_: Exception) { /* Without the ciphertext the key opens nothing. */ }
  }

  /** The cursor and the log lines it covers, in one write: neither can be ahead of the other. */
  fun handled(cursor: String, new: List<Delivery>) {
    val log = if (new.isEmpty()) null else encode((deliveries() + new).takeLast(MAX_DELIVERIES))
    prefs.edit(commit = true) {
      putString(CURSOR, cursor)
      if (log != null) putString(DELIVERIES, log)
    }
  }

  fun deliveries(): List<Delivery> = try {
    val rows = JSONArray(prefs.getString(DELIVERIES, null) ?: "[]")
    List(rows.length()) { rows.getJSONArray(it) }.map { Delivery(it.getLong(0), it.getString(1), it.getLong(2), it.getLong(3), it.getBoolean(4)) }
  } catch (_: JSONException) { emptyList() }

  fun clearDeliveries() = prefs.edit(commit = true) { remove(DELIVERIES) }

  private fun encode(rows: List<Delivery>) =
    JSONArray(rows.map { JSONArray(listOf(it.seq, it.type, it.sentAt, it.receivedAt, it.live)) }).toString()

  /** What is authenticated along with the token, so that it cannot be sent to another host by editing the file. In the LAN the key decides, not the address. */
  private fun bound(origin: String?, tunnel: String?, lan: Lan?) =
    origin.orEmpty() + (if (lan == null) "" else "|${lan.pin}") + (if (tunnel == null) "" else "|$tunnel")

  private fun seal(token: String, bound: String): String {
    val cipher = Cipher.getInstance(CIPHER)
    cipher.init(Cipher.ENCRYPT_MODE, key() ?: createKey())
    cipher.updateAAD(bound.toByteArray())
    return listOf(cipher.iv, cipher.doFinal(token.toByteArray())).joinToString(".") { Base64.encodeToString(it, Base64.NO_WRAP) }
  }

  private fun open(sealed: String, bound: String): String {
    val (iv, text) = sealed.split('.').map { Base64.decode(it, Base64.NO_WRAP) }
    val cipher = Cipher.getInstance(CIPHER)
    cipher.init(Cipher.DECRYPT_MODE, key() ?: throw GeneralSecurityException("key lost"), GCMParameterSpec(128, iv))
    cipher.updateAAD(bound.toByteArray())
    return String(cipher.doFinal(text))
  }

  private fun keystore() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
  private fun key() = keystore().getKey(KEY, null) as SecretKey?

  /** No user authentication: the service reads the token while the phone is locked. */
  private fun createKey(): SecretKey = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
    init(
      KeyGenParameterSpec.Builder(KEY, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
        .build(),
    )
    generateKey()
  }

  private inner class Flag(private val name: String) {
    operator fun getValue(owner: Any?, property: Any?) = prefs.getBoolean(name, false)
    operator fun setValue(owner: Any?, property: Any?, value: Boolean) = prefs.edit(commit = true) { putBoolean(name, value) }
  }

  private inner class Time(private val name: String) {
    operator fun getValue(owner: Any?, property: Any?) = prefs.getLong(name, 0)
    operator fun setValue(owner: Any?, property: Any?, value: Long) = prefs.edit(commit = true) { putLong(name, value) }
  }

  private companion object {
    const val KEY = "zeno_link_token"
    const val CIPHER = "AES/GCM/NoPadding"
    const val MAX_DELIVERIES = 500
    const val ORIGIN = "origin"
    const val TUNNEL = "tunnel"
    const val LAN_ORIGIN = "lan_origin"
    const val LAN_PIN = "lan_pin"
    const val LAN_NAME = "lan_name"
    const val TOKEN = "token"
    const val DEVICE = "device"
    const val SCOPES = "scopes"
    const val CURSOR = "cursor"
    const val REVOKED = "revoked"
    const val DOWN_SINCE = "down_since"
    const val LAST_CHECK = "last_check"
    const val DELIVERIES = "deliveries"
  }
}
