package dev.zeno.link

import kotlin.random.Random

/** Waits between connection attempts: 1 s doubling to 60 s, each up to a quarter longer so that retries spread out. */
internal class Backoff(private val random: Random = Random.Default) {
  private var step = FIRST_MS

  fun next(): Long {
    val wait = step + random.nextLong(step / 4 + 1)
    step = (step * 2).coerceAtMost(LAST_MS)
    return wait
  }

  fun reset() { step = FIRST_MS }

  companion object {
    const val FIRST_MS = 1_000L
    const val LAST_MS = 60_000L
  }
}

/** The collecting phase after connecting: open until nothing arrived for `quietMs`, at most `maxMs`. */
internal class QuietWindow(private val start: Long, private val quietMs: Long, private val maxMs: Long) {
  private var last = start

  fun touch(now: Long) { last = now }
  /** Milliseconds to keep collecting; zero or less when it is over. */
  fun left(now: Long): Long = minOf(last + quietMs, start + maxMs) - now
}
