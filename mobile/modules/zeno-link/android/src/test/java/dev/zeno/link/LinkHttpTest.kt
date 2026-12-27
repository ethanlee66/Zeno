package dev.zeno.link

import java.io.IOException
import java.net.ConnectException
import java.net.SocketException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import java.security.cert.CertPathValidatorException
import javax.net.ssl.SSLException
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLPeerUnverifiedException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LinkHttpTest {
  private val origin = "https://pc.example.ts.net"

  @Test fun `requests stay on the computer and below api`() {
    assertEquals("$origin/api/chat/session?id=a%20b", LinkHttp.apiUrl(origin, "/api/chat/session?id=a%20b").toString())
    assertEquals("$origin:8443/api/overview", LinkHttp.apiUrl("$origin:8443", "/api/overview").toString())
    for (bad in listOf("", "/", "/api", "api/overview", "/mcp", "https://evil.example/api/x", "//evil.example/api/x", ".evil.example/api/x", "@evil.example/api/x",
      "/api/../mcp", "/api/%2e%2e/mcp", "/api/x#y", "/api/remote/pair", "/api/remote/pair?x=1", "/api/x/../remote/pair", "/api/remote/%70air"))
      assertNull(bad, LinkHttp.apiUrl(origin, bad))
  }

  @Test fun `files go to and come from the attachments of a chat`() {
    assertEquals("$origin/api/chat/attachments/s_1?name=a%2Fb.png", LinkHttp.attachmentUrl(origin, "/api/chat/attachments/s_1?name=a%2Fb.png", 1).toString())
    assertEquals("$origin/api/chat/attachments/s_1/ab.png", LinkHttp.attachmentUrl(origin, "/api/chat/attachments/s_1/ab.png", 2).toString())
    val everywhere = listOf("", "/api/chat/attachments", "/api/chat/attachments/", "/api/chat/attachments/s_1/", "/api/chat/attachments//a", "/api/chat/ask", "/api/chat/other/s_1", "/api/chat/other/s_1/a",
      "/api/chat/attachments/../ask", "/api/chat/attachments/%2e%2e/ask", "/api/chat/attachments/..%2f..%2fx", "/api/chat/attachments/s_1/..%2fx", "/api/chat/attachments/s_1/..%5cx",
      "/api/chat/attachments/s_1/a/b", "https://evil.example/api/chat/attachments/s_1/a", "@evil.example/api/chat/attachments/s_1", "/api/chat/attachments/s_1#x")
    for (bad in everywhere + "/api/chat/attachments/s_1/a") assertNull(bad, LinkHttp.attachmentUrl(origin, bad, 1))
    for (bad in everywhere + "/api/chat/attachments/s_1") assertNull(bad, LinkHttp.attachmentUrl(origin, bad, 2))
  }

  @Test fun `files are uploaded as attachments`() {
    assertEquals("$origin/api/chat/attachments/s_1?name=a.png", LinkHttp.uploadUrl(origin, "/api/chat/attachments/s_1?name=a.png").toString())
    for (bad in listOf("", "/api/chat/attachments", "/api/chat/attachments/s_1/a", "/api/chat/ask", "https://evil.example/api/chat/attachments/s_1")) assertNull(bad, LinkHttp.uploadUrl(origin, bad))
  }

  @Test fun `recordings go to the transcription and nowhere near it`() {
    for (good in listOf("/api/voice/transcribe", "/api/voice/transcribe?mime=audio/mp4")) assertEquals("$origin$good", LinkHttp.uploadUrl(origin, good).toString())
    for (bad in listOf("/api/voice", "/api/voice/", "/api/voice/speak", "/api/voice/status", "/api/voice/transcribe/", "/api/voice/transcribe/x", "/api/voice/transcribe#x", "/api/voice/transcribe?x=1#y", "/api/voice/transcribed",
      "/api/voice/./transcribe", "/api/voice/../voice/transcribe", "/api/voice/x/../transcribe", "/api/voice/%2e%2e/voice/transcribe", "/api/voice/%74ranscribe", "/api/voice%2ftranscribe", "/api//voice/transcribe", "/API/voice/transcribe",
      "https://evil.example/api/voice/transcribe", "//evil.example/api/voice/transcribe", "@evil.example/api/voice/transcribe", ".evil.example/api/voice/transcribe"))
      assertNull(bad, LinkHttp.uploadUrl(origin, bad))
  }

  @Test fun `deliverables are fetched by workspace, card and number`() {
    for (good in listOf("/api/deliverables/work/p_1/0", "/api/deliverables/%E5%B7%A5%E4%BD%9C/p_1/12"))
      assertEquals("$origin$good", LinkHttp.deliverableUrl(origin, good).toString())
    for (bad in listOf("", "/api/deliverables", "/api/deliverables/work/p_1", "/api/deliverables/work/p_1/", "/api/deliverables/work//1", "/api/deliverables/work/p_1/1/2", "/api/deliverables/work/p_1/a.html",
      "/api/deliverables/../p_1/1", "/api/deliverables/work/./1", "/api/deliverables/%2e%2E/p_1/1", "/api/deliverables/work/..%2f1/1", "/api/deliverables/work/a%5Cb/1", "/api/deliverables/work/a\\b/1",
      "/api/deliverables/work/p_1/1?x=1", "/api/deliverables/work/p_1/1#x", "/api/proposals/work/p_1/1", "https://evil.example/api/deliverables/work/p_1/1", "@evil.example/api/deliverables/work/p_1/1"))
      assertNull(bad, LinkHttp.deliverableUrl(origin, bad))
  }

  @Test fun `a send id fits a header`() {
    assertTrue(LinkHttp.isSendId("0b8f1c1e-7a51-4c1c-9d5e-1f2a3b4c5d6e"))
    for (bad in listOf("", "1234567", "1234 678", "1234.678", "12345678\n", "é2345678", "x".repeat(65))) assertFalse(bad, LinkHttp.isSendId(bad))
  }

  @Test fun `only Zeno itself can end a pairing`() {
    val refused = """{"ok":false,"code":"unauthorized","error":"…"}"""
    assertTrue(Reply(401, refused).isRevoked)
    assertFalse(Reply(403, refused).isRevoked)
    for (other in listOf("", "<html>Log in</html>", "[]", "{}", """{"code":"unauthorized"}""", """{"ok":false,"code":"pairing_invalid"}"""))
      assertFalse(other, Reply(401, other).isRevoked)
  }

  @Test fun `a token fits a header`() {
    assertTrue(LinkHttp.isToken("zrt_" + "0a".repeat(32)))
    for (bad in listOf("", "zrt_", "abc", "zrt_" + "0a".repeat(32) + "\n", "zrt_" + "0 ".repeat(32))) assertFalse(bad, LinkHttp.isToken(bad))
  }

  @Test fun `transport failures distinguish dns, tls, timeout and unreachable without leaking exception text`() {
    assertEquals(LinkError.PIN_MISMATCH, LinkHttp.classifyFailure(SSLHandshakeException("x").apply { initCause(PinMismatchException()) }))
    assertEquals(LinkError.DNS_FAILED, LinkHttp.classifyFailure(UnknownHostException("secret-host.ts.net")))
    assertEquals(LinkError.TLS_ERROR, LinkHttp.classifyFailure(SSLHandshakeException("cert mismatch")))
    assertEquals(LinkError.TLS_ERROR, LinkHttp.classifyFailure(SSLPeerUnverifiedException("peer unverified")))
    assertEquals(LinkError.TLS_ERROR, LinkHttp.classifyFailure(IOException("wrap", CertPathValidatorException("expired"))))
    assertEquals(LinkError.TIMEOUT, LinkHttp.classifyFailure(SocketTimeoutException("read timed out")))
    assertEquals(LinkError.UNREACHABLE, LinkHttp.classifyFailure(ConnectException("refused")))
    assertEquals(LinkError.LAN_UNREACHABLE, LinkHttp.classifyFailure(ConnectException("refused"), inLan = true))
    assertEquals(LinkError.UNREACHABLE, LinkHttp.classifyFailure(SSLException("Read error", SocketException("Connection reset"))))
    assertEquals(LinkError.FAILED, LinkHttp.classifyFailure(LocalFileException()))
    for (err in LinkError.entries) {
      assertFalse(err.text.contains("secret-host"))
      assertFalse(err.text.contains("zrt_"))
    }
  }

  @Test fun `pairing replies distinguish expired, host, funnel, remote off, rate limit and gateway errors`() {
    val okBody = """{"ok":true,"token":"zrt_${"0a".repeat(32)}","device":{"id":"dev_1","name":"Phone","scopes":["read"]}}"""
    assertNull(Link.classifyPairReply(Reply(200, okBody)))
    assertEquals(LinkError.FAILED, Link.classifyPairReply(Reply(200, """{"ok":true,"token":"bad","device":{}}""")))
    assertEquals(LinkError.PAIRING_INVALID, Link.classifyPairReply(Reply(401, """{"ok":false,"code":"pairing_invalid"}""")))
    assertEquals(LinkError.FORBIDDEN_HOST, Link.classifyPairReply(Reply(403, """{"ok":false,"code":"forbidden_host","error":"forbidden host"}""")))
    assertEquals(LinkError.FORBIDDEN_PUBLIC, Link.classifyPairReply(Reply(403, """{"ok":false,"code":"forbidden_public","error":"public entry points are not accepted"}""")))
    assertEquals(LinkError.FORBIDDEN, Link.classifyPairReply(Reply(403, """{"ok":false,"code":"forbidden","error":"other"}""")))
    for (st in listOf(302, 403)) assertEquals(LinkError.EDGE_BLOCKED, Link.classifyPairReply(Reply(st, "<html>Sign in</html>")))
    assertEquals(LinkError.REMOTE_OFF, Link.classifyPairReply(Reply(404, """{"ok":false,"code":"not_found"}""")))
    assertEquals(LinkError.RATE_LIMITED, Link.classifyPairReply(Reply(429, """{"ok":false,"code":"rate_limited"}""")))
    for (st in listOf(502, 503, 504, 522, 530)) assertEquals(LinkError.UNREACHABLE, Link.classifyPairReply(Reply(st, "Bad Gateway")))
  }
}
