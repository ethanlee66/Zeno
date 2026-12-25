package dev.zeno.link

import kotlin.random.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TimingTest {
  @Test fun `waits double up to a minute, plus up to a quarter`() {
    val backoff = Backoff(Random(1))
    for (step in listOf(1L, 2, 4, 8, 16, 32, 60, 60)) backoff.next().let { assertTrue("$step: $it", it in step * 1000..step * 1250) }
    backoff.reset()
    assertTrue(backoff.next() <= 1250)
  }

  @Test fun `collects until it is quiet`() {
    val window = QuietWindow(start = 1_000, quietMs = 700, maxMs = 3_000)
    assertEquals(700L, window.left(1_000))
    window.touch(1_500)
    assertEquals(500L, window.left(1_700))
    assertEquals(0L, window.left(2_200))
  }

  @Test fun `collects no longer than the maximum`() {
    val window = QuietWindow(start = 0, quietMs = 700, maxMs = 3_000)
    for (t in 0L..2_900 step 100) window.touch(t)
    assertEquals(100L, window.left(2_900))
    assertTrue(window.left(3_000) <= 0)
  }
}
