package dev.zeno.link

import java.net.Proxy
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.util.Base64
import java.util.concurrent.TimeUnit
import javax.net.SocketFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.X509TrustManager
import okhttp3.OkHttpClient
import okhttp3.Protocol

/** Another key than the one in the pairing code. */
internal class PinMismatchException : CertificateException("other key")

/** Connections to the computer in the LAN. Its certificate is self-made: only the key counts, not name, address or date. */
internal object LanTls {
  private const val CONNECT_TIMEOUT_MS = 2_500L
  private val PIN = Regex("[A-Za-z0-9_-]{43}")
  private val NAME = Regex("[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\\.local")
  private val IPV4 = Regex("(?:(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])(?:\\.|$)){4}")

  fun isPin(text: String) = PIN.matches(text)
  fun isName(text: String) = NAME.matches(text)

  /** 10/8, 172.16/12 and 192.168/16, as plain numbers. */
  fun isPrivateIpv4(host: String): Boolean {
    if (!IPV4.matches(host) || host.endsWith('.')) return false
    val (a, b) = host.split('.').map(String::toInt)
    return a == 10 || (a == 172 && b in 16..31) || (a == 192 && b == 168)
  }

  /** SHA-256 of the public key (SubjectPublicKeyInfo) as unpadded Base64url. */
  fun pinOf(cert: X509Certificate): String =
    Base64.getUrlEncoder().withoutPadding().encodeToString(MessageDigest.getInstance("SHA-256").digest(cert.publicKey.encoded))

  /** The start of the pin as the computer shows it: `ABCD:EF01:2345:6789`. */
  fun fingerprint(pin: String): String =
    Base64.getUrlDecoder().decode(pin).take(8).joinToString("") { "%02X".format(it) }.chunked(4).joinToString(":")

  private class Pinned(private val pin: String) : X509TrustManager {
    override fun checkClientTrusted(chain: Array<X509Certificate>, authType: String) = throw CertificateException("no clients")
    override fun checkServerTrusted(chain: Array<X509Certificate>, authType: String) {
      if (pinOf(chain[0]) != pin) throw PinMismatchException()
    }
    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
  }

  /** `sockets`: those of the Wi-Fi itself, so that a VPN app on the phone does not take the connection. */
  fun client(base: OkHttpClient, pin: String, sockets: SocketFactory?): OkHttpClient {
    val trust = Pinned(pin)
    val tls = SSLContext.getInstance("TLS").apply { init(null, arrayOf(trust), null) }
    return base.newBuilder()
      .proxy(Proxy.NO_PROXY)
      .protocols(listOf(Protocol.HTTP_1_1))
      .connectTimeout(CONNECT_TIMEOUT_MS, TimeUnit.MILLISECONDS)
      .sslSocketFactory(tls.socketFactory, trust)
      // The key has already said who it is. Loopback: for tests, and never in a pairing code.
      .hostnameVerifier { host, _ -> isPrivateIpv4(host) || host == "127.0.0.1" }
      .apply { if (sockets != null) socketFactory(sockets) }
      .build()
  }
}
