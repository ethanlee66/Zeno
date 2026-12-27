package dev.zeno.link

import java.io.File
import java.security.KeyStore
import java.security.cert.X509Certificate
import java.util.concurrent.atomic.AtomicInteger
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLServerSocket
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** A real TLS connection with a self-made certificate, as the computer uses one in the LAN. */
class LanTlsTest {
  private val password = "testpass".toCharArray()
  private val keys = KeyStore.getInstance("PKCS12").apply {
    val file = File.createTempFile("zeno-lan", ".p12").apply { delete() }
    // Out of date, and for no address: only the key counts.
    val made = ProcessBuilder(
      "keytool", "-genkeypair", "-alias", "lan", "-keyalg", "EC", "-groupname", "secp256r1", "-dname", "CN=Zeno LAN", "-startdate", "-10d", "-validity", "1",
      "-keystore", file.path, "-storetype", "PKCS12", "-storepass", String(password),
    ).redirectErrorStream(true).start()
    val said = made.inputStream.bufferedReader().readText()
    check(made.waitFor() == 0) { said }
    file.inputStream().use { load(it, password) }
    file.delete()
  }
  private val pin = LanTls.pinOf(keys.getCertificate("lan") as X509Certificate)
  private val server = SSLContext.getInstance("TLS").run {
    init(KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm()).apply { init(keys, password) }.keyManagers, null, null)
    serverSocketFactory.createServerSocket(0) as SSLServerSocket
  }
  private val origin = "https://127.0.0.1:${server.localPort}"
  private val paired = Paired(null, null, Lan(origin, pin, null), "zrt_" + "0a".repeat(32), "phone", emptyList())
  private val http = LinkHttp()

  @After fun stop() = server.close()

  /** Takes requests; `answer` null: hangs up instead of answering. */
  private fun serve(answer: String?): AtomicInteger {
    val requests = AtomicInteger()
    thread(isDaemon = true) {
      while (!server.isClosed) try {
        server.accept().use { socket ->
          if (socket.getInputStream().read() < 0) return@use
          requests.incrementAndGet()
          if (answer != null) socket.getOutputStream().run { write(answer.toByteArray()); flush() }
        }
      } catch (_: java.io.IOException) { /* Closed, or the client refused the key. */ }
    }
    return requests
  }
  private fun post(way: Way) = runBlocking { http.request(paired, way, "POST", "/api/todos/add", "{}", 5_000, null) }

  @Test fun `only the computer with the right key is asked`() {
    val requests = serve("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
    assertEquals(200, post(paired.way(Channel.LAN)).status)
    assertEquals(1, requests.get())
    val refused = assertThrows(LinkException::class.java) { post(Way(origin, "A".repeat(43))) }
    assertEquals(LinkError.PIN_MISMATCH to true, refused.error to refused.unsent)
    // Without a pin, an ordinary certificate counts, and this one is none.
    assertEquals(LinkError.TLS_ERROR, assertThrows(LinkException::class.java) { post(Way(origin, null)) }.error)
    assertEquals(1, requests.get())
  }

  @Test fun `what may have arrived is not marked as unsent`() {
    serve(null)
    val cut = assertThrows(LinkException::class.java) { post(paired.way(Channel.LAN)) }
    assertEquals(LinkError.LAN_UNREACHABLE to false, cut.error to cut.unsent)
    server.close()
    val nobody = assertThrows(LinkException::class.java) { post(paired.way(Channel.LAN)) }
    assertEquals(LinkError.LAN_UNREACHABLE to true, nobody.error to nobody.unsent)
  }

  @Test fun `addresses, names and the fingerprint`() {
    for (ok in listOf("10.0.0.1", "172.16.0.1", "172.31.255.254", "192.168.1.23")) assertTrue(ok, LanTls.isPrivateIpv4(ok))
    for (bad in listOf("", "127.0.0.1", "169.254.1.1", "100.64.0.2", "172.15.0.1", "172.32.0.1", "8.8.8.8", "192.168.1.256", "192.168.1", "192.168.1.2.", "192.168.1.2.3", "10.example")) assertFalse(bad, LanTls.isPrivateIpv4(bad))
    assertTrue(LanTls.isName("my-mac.local"))
    for (bad in listOf("evil.example", "-a.local", "a.b.local", "A.local")) assertFalse(bad, LanTls.isName(bad))
    assertEquals("0000:0000:0000:0000", LanTls.fingerprint("A".repeat(43)))
  }
}
