package dev.zeno.link

import dev.zeno.link.Channel.LAN
import dev.zeno.link.Channel.REMOTE
import dev.zeno.link.Channel.TUNNEL
import org.junit.Assert.assertEquals
import org.junit.Test

class ChannelRouterTest {
  @Test fun `the LAN leads only where the computer has answered`() {
    assertEquals(listOf(REMOTE), channels(listOf(REMOTE), hasLan = false, onWifi = true, lanWorks = false))
    assertEquals(listOf(LAN), channels(emptyList(), hasLan = true, onWifi = false, lanWorks = false))
    assertEquals(listOf(REMOTE), channels(listOf(REMOTE), hasLan = true, onWifi = false, lanWorks = false))
    assertEquals(listOf(REMOTE, LAN), channels(listOf(REMOTE), hasLan = true, onWifi = true, lanWorks = false))
    assertEquals(listOf(LAN, REMOTE), channels(listOf(REMOTE), hasLan = true, onWifi = true, lanWorks = true))
  }

  @Test fun `of two ways from outside the one that answered last leads`() {
    val both = Paired("https://pc.example.ts.net", "https://zeno.example.com", null, "token", "phone", emptyList())
    assertEquals(listOf(REMOTE, TUNNEL), both.outside(null))
    assertEquals(listOf(TUNNEL, REMOTE), both.outside(TUNNEL))
    assertEquals(listOf(LAN, TUNNEL, REMOTE), channels(both.outside(TUNNEL), hasLan = true, onWifi = true, lanWorks = true))
    assertEquals(listOf(TUNNEL), Paired(null, "https://zeno.example.com", null, "token", "phone", emptyList()).outside(REMOTE))
    assertEquals("https://zeno.example.com", both.way(TUNNEL).origin)
  }
}
