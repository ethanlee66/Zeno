package dev.zeno.link

import java.io.ByteArrayInputStream
import java.io.File
import okio.Buffer
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class LinkFilesTest {
  @get:Rule val folder = TemporaryFolder()
  private val dir get() = File(folder.root, "cache")
  private fun LinkFiles.add(path: String, size: Int, age: Long = 0): File =
    keep(temporary().apply { writeBytes(ByteArray(size)) }, path).apply { if (age > 0) setLastModified(System.currentTimeMillis() - age * 1000) }

  @Test fun `finds what it keeps, by a name that says nothing`() {
    val files = LinkFiles(dir)
    assertNull(files.cached("/a/../b"))
    val kept = files.add("/a/../b", 3)
    assertEquals(kept, files.cached("/a/../b"))
    assertEquals(dir, kept.parentFile)
    assertTrue(kept.name.matches(Regex("[0-9a-f]{64}")))
    files.wipe()
    assertNull(files.cached("/a/../b"))
    assertFalse(dir.exists())
  }

  @Test fun `the ones not used for longest go first`() {
    val files = LinkFiles(dir, maxBytes = 100)
    files.add("a", 40, age = 30)
    files.add("b", 40, age = 20)
    files.cached("a")
    files.add("c", 40)
    assertNotNull(files.cached("a"))
    assertNull(files.cached("b"))
    files.add("large", 200)
    assertEquals("the new one always stays", listOf(files.cached("large")), dir.listFiles()!!.toList())
  }

  @Test fun `only files from here are shared, under their real name`() {
    val files = LinkFiles(dir)
    val kept = files.add("a", 3)
    assertEquals(kept, files.own(kept.path))
    val other = folder.newFile("secret")
    for (bad in listOf(null, "", other.path, dir.path, "${dir.path}/../secret", "${dir.path}/none")) assertNull(bad, files.own(bad))
    val copy = files.share(kept, "../报告.pdf")
    assertEquals("报告.pdf", copy.name)
    assertEquals(3L, copy.length())
    assertEquals(File(folder.root, "cache_shared"), copy.parentFile!!.parentFile)
    copy.parentFile!!.setLastModified(1)
    assertTrue(files.share(files.add("b", 1), "b.txt").exists())
    assertFalse("old copies go", copy.exists())
    files.wipe()
    assertFalse(File(folder.root, "cache_shared").exists())
  }

  @Test fun `names and types for other apps`() {
    val names = mapOf("a.pdf" to "a.pdf", "x/y\\z.md" to "z.md", "a\u202Egnp.exe\n" to "agnp.exe", "..hidden" to "hidden", "" to "file", ".." to "file", "?.png" to "png", "Makefile" to "Makefile")
    for ((name, safe) in names) assertEquals(safe, safeName(name))
    assertEquals("长".repeat(60) + ".docx", safeName("长".repeat(200) + ".docx"))
    val known = { end: String -> mapOf("pdf" to "application/pdf", "ts" to "video/mp2ts")[end] }
    assertEquals(listOf("application/pdf", "text/plain", "application/octet-stream"), listOf("A.PDF", "a.ts", "a").map { mimeType(it, known) })
  }

  @Test fun `pictures keep their shape`() {
    assertEquals(2000 to 1500, fit(4000, 3000, 2000))
    assertEquals(1 to 2000, fit(1, 90_000, 2000))
    assertEquals(800 to 600, fit(800, 600, 2000))
  }

  @Test fun `copies up to a limit`() {
    val file = folder.newFile()
    assertTrue(ByteArrayInputStream(ByteArray(10)).copyUpTo(10, file))
    assertEquals(10L, file.length())
    assertFalse(ByteArrayInputStream(ByteArray(11)).copyUpTo(10, file))
  }

  @Test fun `sends exactly the announced length`() {
    val bytes = ByteArray(200_000) { it.toByte() }
    val sent = Buffer().also { FileBody(bytes.size.toLong(), ByteArrayInputStream(bytes)).writeTo(it) }
    assertArrayEquals(bytes, sent.readByteArray())
    assertThrows(LocalFileException::class.java) { FileBody(10, ByteArrayInputStream(ByteArray(9))).writeTo(Buffer()) }
  }
}
