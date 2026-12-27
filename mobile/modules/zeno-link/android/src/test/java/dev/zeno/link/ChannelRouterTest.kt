package dev.zeno.link

import dev.zeno.link.Channel.LAN
import dev.zeno.link.Channel.REMOTE
import org.junit.Assert.assertEquals
import org.junit.Test

class ChannelRouterTest {
  @Test fun `the LAN leads only where the computer has answered`() {
    assertEquals(listOf(REMOTE), channels(hasRemote = true, hasLan = false, onWifi = true, lanWorks = false))
    assertEquals(listOf(LAN), channels(hasRemote = false, hasLan = true, onWifi = false, lanWorks = false))
    assertEquals(listOf(REMOTE), channels(hasRemote = true, hasLan = true, onWifi = false, lanWorks = false))
    assertEquals(listOf(REMOTE, LAN), channels(hasRemote = true, hasLan = true, onWifi = true, lanWorks = false))
    assertEquals(listOf(LAN, REMOTE), channels(hasRemote = true, hasLan = true, onWifi = true, lanWorks = true))
  }
}
