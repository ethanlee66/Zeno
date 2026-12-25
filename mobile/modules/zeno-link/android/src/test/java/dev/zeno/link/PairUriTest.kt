package dev.zeno.link

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PairUriTest {
  private val secret = "0123456789abcdef".repeat(4)

  @Test fun `accepts what the computer shows`() {
    val uri = PairUri.parse("zeno://pair?u=https%3A%2F%2Fpc.example.ts.net#$secret")!!
    assertEquals("https://pc.example.ts.net", uri.origin)
    assertEquals(secret, uri.secret)
    assertEquals("https://pc.example.ts.net:8443", PairUri.parse("zeno://pair?u=https%3A%2F%2Fpc.example.ts.net%3A8443#$secret")!!.origin)
  }

  @Test fun `refuses everything else`() {
    val good = "https%3A%2F%2Fpc.example.ts.net"
    for (bad in listOf(
      "", "zeno://pair", "https://pair?u=$good#$secret", "ZENO://pair?u=$good#$secret", "zeno://other?u=$good#$secret",
      "zeno://pair/?u=$good#$secret", "zeno://pair?u=$good", "zeno://pair?u=$good#", "zeno://pair?u=$good#${secret.dropLast(1)}",
      "zeno://pair?u=$good#${secret}0", "zeno://pair?u=$good#${secret.uppercase()}", "zeno://pair?u=$good#$secret\n", " zeno://pair?u=$good#$secret",
      "zeno://pair?u=$good&u=$good#$secret", "zeno://pair?x=1&u=$good#$secret", "zeno://pair?u=#$secret", "zeno://pair?u=%zz#$secret",
      "zeno://pair?u=http%3A%2F%2Fpc.example.ts.net#$secret", "zeno://pair?u=pc.example.ts.net#$secret", "zeno://pair?u=https%3A%2F%2F#$secret",
      "zeno://pair?u=$good%2F#$secret", "zeno://pair?u=$good%2Fpath#$secret", "zeno://pair?u=$good%3Fq%3D1#$secret", "zeno://pair?u=$good%23x#$secret",
      "zeno://pair?u=https%3A%2F%2Fpc.example.ts.net%40evil.example#$secret", "zeno://pair?u=https%3A%2F%2F%40pc.example.ts.net#$secret",
      "zeno://pair?u=https%3A%2F%2Fpc.example.ts.net%5Cx#$secret", "zeno://pair?u=https%3A%2F%2Fpc.example.ts.net%20#$secret", "zeno://pair?u=$good%3A99999#$secret",
    )) assertNull(bad, PairUri.parse(bad))
  }
}
