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

  @Test fun `the LAN is named alone or next to the other address`() {
    val pin = "A1_-".repeat(10) + "abc"
    val lan = "l=https%3A%2F%2F192.168.1.23%3A3724&p=$pin"
    val alone = PairUri.parse("zeno://pair?$lan&lh=my-mac.local#$secret")!!
    assertNull(alone.origin)
    assertEquals(listOf("https://192.168.1.23:3724", pin, "my-mac.local"), alone.lan!!.run { listOf(origin, this.pin, name) })
    val both = PairUri.parse("zeno://pair?u=https%3A%2F%2Fpc.example.ts.net&$lan#$secret")!!
    assertEquals(listOf("https://pc.example.ts.net", "https://192.168.1.23:3724", null), listOf(both.origin, both.lan!!.origin, both.lan.name))
    val at = { host: String -> "l=https%3A%2F%2F$host&p=$pin" }
    for (bad in listOf(
      "", "&$lan", "$lan&u=https%3A%2F%2Fpc.example.ts.net", "u=https%3A%2F%2Fpc.example.ts.net&", "u=https%3A%2F%2Fpc.example.ts.net$lan", "$lan&$lan", "$lan&x=1",
      "p=$pin", "l=https%3A%2F%2F192.168.1.23%3A3724", "l=http%3A%2F%2F192.168.1.23%3A3724&p=$pin", "${lan}d", "$lan&lh=evil.example", "$lan&lh=.local",
      at("192.168.1.23"), at("8.8.8.8%3A3724"), at("127.0.0.1%3A3724"), at("100.64.0.2%3A3724"), at("172.32.0.1%3A3724"), at("my-mac.local%3A3724"), at("192.168.1.23%3A3724%2Fx"),
    )) assertNull(bad, PairUri.parse("zeno://pair?$bad#$secret"))
  }

  @Test fun `a public address stands alone or between the others`() {
    val (u, t) = listOf("u=https%3A%2F%2Fpc.example.ts.net", "t=https%3A%2F%2Fzeno.example.com")
    val lan = "l=https%3A%2F%2F192.168.1.23%3A3724&p=" + "A1_-".repeat(10) + "abc"
    for (query in listOf(t, "$u&$t", "$t&$lan", "$u&$t&$lan")) {
      val uri = PairUri.parse("zeno://pair?$query#$secret")!!
      assertEquals(query, listOf("https://zeno.example.com", u in query, lan in query), listOf(uri.tunnel, uri.origin != null, uri.lan != null))
    }
    for (bad in listOf("$t&$u", "$t&$t", "$lan&$t", "&$t", "$t&", "$u$t", "t=", "t=http%3A%2F%2Fzeno.example.com", "t=https%3A%2F%2Fzeno.example.com%2Fx")) {
      assertNull(bad, PairUri.parse("zeno://pair?$bad#$secret"))
    }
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
