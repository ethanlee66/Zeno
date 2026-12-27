package dev.zeno.link

/** `LAN`: straight to the computer in the same Wi-Fi. `REMOTE`: over the private network, from anywhere. */
internal enum class Channel { LAN, REMOTE }

/** Where a request goes. `pin`: the key the computer has to prove in the LAN; null: an ordinary certificate counts. */
internal class Way(val origin: String, val pin: String?)

/** The computer in the LAN. Its address can change; `name` (`pc.local`) helps to find it again. */
internal class Lan(@Volatile var origin: String, val pin: String, val name: String?)

/**
 * The ways to try, best first. The LAN leads only after the computer answered there (`lanWorks`): in every other Wi-Fi,
 * requests would first wait for an address that nobody has.
 */
internal fun channels(hasRemote: Boolean, hasLan: Boolean, onWifi: Boolean, lanWorks: Boolean): List<Channel> = when {
  !hasLan -> listOf(Channel.REMOTE)
  !hasRemote -> listOf(Channel.LAN)
  lanWorks -> listOf(Channel.LAN, Channel.REMOTE)
  onWifi -> listOf(Channel.REMOTE, Channel.LAN)
  else -> listOf(Channel.REMOTE)
}
