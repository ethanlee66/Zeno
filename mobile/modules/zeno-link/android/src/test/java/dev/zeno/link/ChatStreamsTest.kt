package dev.zeno.link

import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit.MILLISECONDS
import java.util.concurrent.TimeUnit.SECONDS
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** The whole way from a socket to the events JS gets. */
class ChatStreamsTest {
  private val server = ServerSocket(0)
  private val paired = Paired("http://127.0.0.1:${server.localPort}", null, null, "zrt_" + "0a".repeat(32), "phone", emptyList())
  private val told = LinkedBlockingQueue<Map<String, Any?>>()
  private val revoked = LinkedBlockingQueue<Paired>()
  private val http = LinkHttp()
  private val streams = ChatStreams({ told.add(it) }, { revoked.add(it) }, { System.nanoTime() / 1_000_000 })
  private val ok = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nConnection: close\r\n\r\n"

  @After fun stop() {
    streams.closeAll()
    server.close()
  }

  private fun open(id: String, path: String = "/api/chat/ask", sendId: String? = null) =
    streams.open(id) { http.chat(paired, listOf(paired.way(Channel.REMOTE)), path, """{"message":"hi"}""", sendId)?.let { paired to it } }
  private fun next() = told.poll(5, SECONDS)
  private fun end(id: String, reason: String, status: Int? = null, body: String? = null) = mapOf("id" to id, "kind" to "end", "reason" to reason, "status" to status, "body" to body)
  private fun silent() = assertNull(told.poll(300, MILLISECONDS))

  /** Takes one connection and reads its request: the head, then the body. */
  private fun accept(): Triple<Socket, List<String>, String> {
    val socket = server.accept()
    val reader = socket.getInputStream().bufferedReader()
    val head = generateSequence { reader.readLine().takeIf { it.isNotEmpty() } }.toList()
    val length = head.first { it.startsWith("Content-Length: ") }.substringAfter(": ").toInt()
    return Triple(socket, head, String(CharArray(length) { reader.read().toChar() }))
  }
  private fun Socket.say(text: String) = getOutputStream().run { write(text.toByteArray()); flush() }

  @Test fun `an answer from start to end`() {
    open("a", sendId = "send-001")
    val (socket, head, body) = accept()
    assertEquals("POST /api/chat/ask HTTP/1.1", head[0])
    for (line in listOf("Authorization: Bearer ${paired.token}", "Accept: text/event-stream", "Accept-Encoding: identity", "X-Zeno-Send-Id: send-001", "Content-Type: application/json"))
      assertTrue(line, line in head)
    assertEquals("""{"message":"hi"}""", body)
    val long = "x".repeat(3_000_000)
    socket.say("$ok: ping\n\nid: 1\nevent: delta\ndata: {\"text\":\"a\"}\n\nid: 2\nevent: delta\ndata: {\"text\":\"b\"}\n\nevent: note\ndata: {}\n\nid: 3\nevent: done\ndata: $long\n\n")
    socket.close()
    assertEquals(mapOf("id" to "a", "kind" to "open"), next())
    assertEquals(mapOf("id" to "a", "kind" to "frame", "event" to "delta", "data" to """{"text":"ab"}""", "seq" to 2.0), next())
    assertEquals(mapOf("id" to "a", "kind" to "frame", "event" to "note", "data" to "{}", "seq" to null), next())
    assertEquals(mapOf("id" to "a", "kind" to "frame", "event" to "done", "data" to long, "seq" to 3.0), next())
    assertEquals(end("a", "closed", 200), next())
    silent()
  }

  @Test fun `text goes out while the stream is quiet`() {
    open("a")
    val socket = accept().first
    socket.say(ok + "id: 1\nevent: delta\ndata: {\"text\":\"a\"}\n\n")
    next()
    assertEquals(1.0, next()!!["seq"])
    socket.close()
  }

  @Test fun `other answers are refused, and only Zeno ends the pairing`() {
    val gone = """{"ok":false,"code":"unauthorized"}"""
    for ((status, type, body) in listOf(Triple(409, "application/json", "{}"), Triple(200, "text/html", "<p>"), Triple(401, "text/html", "<p>"), Triple(401, "application/json", gone))) {
      open("a")
      val socket = accept().first
      socket.say("HTTP/1.1 $status X\r\nContent-Type: $type\r\nContent-Length: ${body.length}\r\n\r\n$body")
      assertEquals(end("a", "refused", status, body), next())
      assertEquals(if (body == gone) paired else null, revoked.poll(if (body == gone) 5_000 else 100, MILLISECONDS))
      socket.close()
    }
    silent()
  }

  @Test fun `a request that breaks is not sent again`() {
    open("a")
    accept().first.close()
    assertEquals(end("a", "unreachable"), next())
    server.soTimeout = 300
    assertThrows(java.net.SocketTimeoutException::class.java) { server.accept() }
  }

  @Test fun `nothing is sent for what is not allowed`() {
    open("a", path = "/mcp")
    assertEquals(end("a", "refused"), next())
    open("a", sendId = "a\nb")
    assertEquals(end("a", "refused"), next())
    streams.open("a") { null }
    assertEquals(end("a", "refused"), next())
  }

  @Test fun `a closed stream says nothing more`() {
    open("a")
    val socket = accept().first
    socket.say(ok)
    next()
    assertThrows(LinkException::class.java) { open("a") }
    streams.close("a")
    streams.close("a")
    silent()
    assertEquals("the connection is given up", -1, socket.getInputStream().read())
  }

  @Test fun `an ended pairing ends every stream once`() {
    open("a")
    val socket = accept().first
    socket.say(ok)
    next()
    open("b")
    accept()
    streams.endAll()
    assertEquals(setOf(end("a", "closed", 200), end("b", "unreachable")), setOf(next(), next()))
    silent()
  }

  @Test fun `open streams leave room for requests`() {
    val sockets = List(12) { open("s$it"); accept().first.apply { say(ok) } }
    repeat(12) { next() }
    thread { accept().first.say("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}") }
    assertEquals("{}", runBlocking { http.request(paired, paired.way(Channel.REMOTE), "POST", "/api/x", "{}", 5_000, null) }.body)
    sockets.forEach(Socket::close)
  }

  @Test fun `the next way is taken only when nothing went out over the first`() {
    val nobody = ServerSocket(0).use { Way("http://127.0.0.1:${it.localPort}", null) }
    val here = paired.way(Channel.REMOTE)
    streams.open("a") { http.chat(paired, listOf(nobody, here), "/api/chat/ask", "{}", null)?.let { paired to it } }
    accept().first.use { it.say(ok) }
    assertEquals(listOf(mapOf("id" to "a", "kind" to "open"), end("a", "closed", 200)), listOf(next(), next()))
    streams.open("b") { http.chat(paired, listOf(here, here), "/api/chat/ask", "{}", null)?.let { paired to it } }
    accept().first.close()
    assertEquals(end("b", "unreachable"), next())
    server.soTimeout = 300
    assertThrows(java.net.SocketTimeoutException::class.java) { server.accept() }
  }
}
