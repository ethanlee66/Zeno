package dev.zeno.link

import java.net.URLDecoder
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/**
 * `zeno://pair?<ways>#<64 hex secret>`, as shown by the computer. The ways, percent-encoded and at least one of them:
 * `u=<https origin>` over the private network, `t=<https origin>` over a public address, and for the LAN `l=<https origin>&p=<pin>`, maybe with `&lh=<name>.local`.
 * Not a data class: `toString` would print the secret.
 */
internal class PairUri private constructor(val origin: String?, val tunnel: String?, val lan: Lan?, val secret: String) {
  companion object {
    private const val VALUE = "([A-Za-z0-9._~%-]{1,512})"
    /** An `&`, except in front of the first. */
    private const val NEXT = "(?:(?<=\\?)|(?<!\\?)&)"
    private val SHAPE = Regex("zeno://pair\\?(?:u=$VALUE)?(?:${NEXT}t=$VALUE)?(?:${NEXT}l=$VALUE&p=$VALUE(?:&lh=$VALUE)?)?#([0-9a-f]{64})")

    /** Null for anything but the exact form. */
    fun parse(text: String): PairUri? {
      val (u, t, l, pin, name, secret) = SHAPE.matchEntire(text)?.destructured ?: return null
      if (u.isEmpty() && t.isEmpty() && l.isEmpty()) return null
      val origin = if (u.isEmpty()) null else httpsOrigin(u) ?: return null
      val tunnel = if (t.isEmpty()) null else httpsOrigin(t) ?: return null
      val lan = if (l.isEmpty()) null else {
        val at = httpsOrigin(l) ?: return null
        val (host) = at.removePrefix("https://").split(':').takeIf { it.size == 2 } ?: return null
        if (!LanTls.isPrivateIpv4(host) || !LanTls.isPin(pin) || !(name.isEmpty() || LanTls.isName(name))) return null
        Lan(at, pin, name.ifEmpty { null })
      }
      return PairUri(origin, tunnel, lan, secret)
    }

    private fun httpsOrigin(encoded: String): String? {
      val url = try { URLDecoder.decode(encoded, "UTF-8") } catch (_: IllegalArgumentException) { return null }
      // Whatever follows the host and port (path, query, fragment) or precedes it (user info) needs one of these.
      if (!url.startsWith("https://") || url.drop("https://".length).any { it in "/\\?#@" || it.isWhitespace() || it.isISOControl() }) return null
      return url.toHttpUrlOrNull()?.toString()?.removeSuffix("/")
    }
  }
}
