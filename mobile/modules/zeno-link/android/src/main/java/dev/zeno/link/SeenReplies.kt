package dev.zeno.link

/**
 * The last answers that came with an ETag, so the computer sends an unchanged one only once. In memory only, for one
 * pairing at a time. The answers used longest ago go first.
 */
internal class SeenReplies(private val maxChars: Int = 4_000_000) {
  class Seen(val etag: String, val body: String)

  private var owner: Paired? = null
  private var chars = 0
  private val replies = LinkedHashMap<String, Seen>(16, 0.75f, true)

  @Synchronized fun find(paired: Paired, url: String): Seen? {
    if (owner !== paired) {
      forget()
      owner = paired
    }
    return replies[url]
  }

  /** An answer that arrives after its pairing ended is not kept. */
  @Synchronized fun keep(paired: Paired, url: String, etag: String?, body: String) {
    if (owner !== paired) return
    replies.remove(url)?.let { chars -= it.body.length }
    if (etag == null || !ETAG.matches(etag) || body.length > maxChars) return
    replies[url] = Seen(etag, body)
    chars += body.length
    val oldest = replies.values.iterator()
    while (chars > maxChars) {
      chars -= oldest.next().body.length
      oldest.remove()
    }
  }

  @Synchronized fun forget() {
    owner = null
    chars = 0
    replies.clear()
  }

  private companion object {
    /** Checked before use: OkHttp quotes a header value it cannot send in its exception. */
    val ETAG = Regex("(W/)?\"[!#-~]{1,128}\"")
  }
}
