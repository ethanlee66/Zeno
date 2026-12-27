package dev.zeno.link

/** `LAN`: straight to the computer in the same Wi-Fi. From anywhere: `REMOTE` over the private network, `TUNNEL` over a public address. */
internal enum class Channel { LAN, REMOTE, TUNNEL }

/** Where a request goes. `pin`: the key the computer has to prove in the LAN; null: an ordinary certificate counts. */
internal class Way(val origin: String, val pin: String?)

/** The computer in the LAN. Its address can change; `name` (`pc.local`) helps to find it again. */
internal class Lan(@Volatile var origin: String, val pin: String, val name: String?)

/**
 * The ways to try, best first. `outside`: those that work from anywhere, in the order to try them. The LAN leads only after the computer answered there (`lanWorks`): in every other Wi-Fi,
 * requests would first wait for an address that nobody has.
 */
internal fun channels(outside: List<Channel>, hasLan: Boolean, onWifi: Boolean, lanWorks: Boolean): List<Channel> = when {
  !hasLan -> outside
  lanWorks || outside.isEmpty() -> listOf(Channel.LAN) + outside
  onWifi -> outside + Channel.LAN
  else -> outside
}
