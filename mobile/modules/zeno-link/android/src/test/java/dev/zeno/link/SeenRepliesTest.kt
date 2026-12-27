package dev.zeno.link

import java.net.ServerSocket
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SeenRepliesTest {
  private val server = ServerSocket(0)
  private val paired = device("0a")
  private val url = "https://pc.example.ts.net/api/overview"
  private val tag = "W/\"1f\""

  @After fun stop() = server.close()

  private fun device(token: String) = Paired("http://127.0.0.1:${server.localPort}", null, null, "zrt_" + token.repeat(32), "phone", emptyList())
  private fun SeenReplies.body(of: Paired, url: String) = find(of, url)?.body

  @Test fun `the last answer is kept for its own pairing only`() {
    val seen = SeenReplies()
    assertNull(seen.find(paired, url))
    seen.keep(paired, url, tag, "one")
    seen.keep(paired, url, tag, "two")
    assertEquals("two", seen.body(paired, url))
    assertNull(seen.find(device("0b"), url))
    assertNull(seen.find(paired, url))
    seen.keep(paired, url, tag, "one")
    seen.forget()
    seen.keep(paired, url, tag, "late")
    assertNull(seen.find(paired, url))
  }

  @Test fun `an answer without a usable tag replaces the old one`() {
    val seen = SeenReplies()
    for (bad in listOf(null, "", "1f", "\"\n\"", "\"é\"", "\"a\"b\"")) {
      seen.find(paired, url)
      seen.keep(paired, url, tag, "old")
      seen.keep(paired, url, bad, "new")
      assertNull(bad, seen.find(paired, url))
    }
  }

  @Test fun `the answers used longest ago make room`() {
    val seen = SeenReplies(maxChars = 10)
    seen.find(paired, "a")
    seen.keep(paired, "a", tag, "aaaa")
    seen.keep(paired, "b", tag, "bbbb")
    seen.find(paired, "a")
    seen.keep(paired, "c", tag, "cccc")
    assertEquals(listOf("aaaa", null, "cccc"), listOf("a", "b", "c").map { seen.body(paired, it) })
    seen.keep(paired, "d", tag, "d".repeat(11))
    assertEquals(listOf("aaaa", "cccc", null), listOf("a", "c", "d").map { seen.body(paired, it) })
  }

  /** Answers one request per connection and returns the heads it got. */
  private fun answering(vararg answers: String): MutableList<List<String>> {
    val heads = mutableListOf<List<String>>()
    thread(isDaemon = true) {
      for (answer in answers) server.accept().use { socket ->
        val reader = socket.getInputStream().bufferedReader()
        heads += generateSequence { reader.readLine().takeIf { it.isNotEmpty() } }.toList()
        socket.getOutputStream().run { write(answer.toByteArray()); flush() }
      }
    }
    return heads
  }
  private fun answer(status: String, tag: String?, body: String) =
    "HTTP/1.1 $status\r\nConnection: close\r\n" + (tag?.let { "ETag: $it\r\n" } ?: "") + (if (body.isEmpty()) "\r\n" else "Content-Type: application/json\r\nContent-Length: ${body.length}\r\n\r\n$body")

  @Test fun `an unchanged answer reads like the first one`() = runBlocking {
    val http = LinkHttp()
    val heads = answering(
      answer("200 OK", tag, """{"n":1}"""),
      answer("304 Not Modified", tag, ""),
      answer("503 Service Unavailable", null, """{"ok":false}"""),
      answer("200 OK", "W/\"2f\"", """{"n":2}"""),
      answer("304 Not Modified", "W/\"2f\"", ""),
      answer("200 OK", null, """{"n":3}"""),
    )
    suspend fun get() = http.request(paired, paired.way(Channel.REMOTE), "GET", "/api/overview", null, 5_000, null).let { it.status to it.body }
    assertEquals(200 to """{"n":1}""", get())
    assertEquals(200 to """{"n":1}""", get())
    assertEquals(503 to """{"ok":false}""", get())
    assertEquals(200 to """{"n":2}""", get())
    assertEquals(200 to """{"n":2}""", get())
    http.forgetReplies()
    assertEquals(200 to """{"n":3}""", get())
    val sent = heads.map { head -> head.find { it.startsWith("If-None-Match: ") }?.substringAfter(": ") }
    assertEquals(listOf(null, tag, tag, tag, "W/\"2f\"", null), sent)
  }
}
