package dev.zeno.link

import java.net.URLDecoder
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/** `zeno://pair?u=<percent-encoded https origin>#<64 hex secret>`, as shown by the computer. Not a data class: `toString` would print the secret. */
internal class PairUri private constructor(val origin: String, val secret: String) {
  companion object {
    private val SHAPE = Regex("zeno://pair\\?u=([A-Za-z0-9._~%-]{1,512})#([0-9a-f]{64})")

    /** Null for anything but the exact form. */
    fun parse(text: String): PairUri? {
      val (encoded, secret) = SHAPE.matchEntire(text)?.destructured ?: return null
      val url = try { URLDecoder.decode(encoded, "UTF-8") } catch (_: IllegalArgumentException) { return null }
      // Whatever follows the host and port (path, query, fragment) or precedes it (user info) needs one of these.
      if (!url.startsWith("https://") || url.drop("https://".length).any { it in "/\\?#@" || it.isWhitespace() || it.isISOControl() }) return null
      val origin = url.toHttpUrlOrNull() ?: return null
      return PairUri(origin.toString().removeSuffix("/"), secret)
    }
  }
}
