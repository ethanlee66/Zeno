package dev.zeno.link

import android.content.Context
import android.content.res.AssetFileDescriptor
import android.net.Uri
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody
import okio.BufferedSink

/** Reading or writing on the phone went wrong, which says nothing about the connection. */
internal class LocalFileException : IOException("file")

/** Attachments shown in chats, in the app's private cache: the screen gets a file and never needs the token. */
internal class LinkFiles(private val dir: File, private val maxBytes: Long = 50L * 1024 * 1024) {
  /** All that [SharedFiles] can hand to other apps, see `zeno_shared_files.xml`. */
  private val shared = File(dir.path + "_shared")

  /** The use counts as new, so what is on screen again is not the next to go. */
  fun cached(path: String): File? = file(path).takeIf { it.isFile }?.also { it.setLastModified(System.currentTimeMillis()) }

  /** Next to the others: [keep] can rename it, and one left behind by a crash goes with the oldest. */
  fun temporary(): File = try {
    dir.mkdirs()
    File.createTempFile("part", null, dir)
  } catch (_: IOException) { throw LinkException(LinkError.FAILED) }

  /** Takes over a complete download. */
  fun keep(temporary: File, path: String): File {
    val file = file(path)
    if (!temporary.renameTo(file)) throw LinkException(LinkError.FAILED)
    trim(file)
    return file
  }

  /** The file behind a path that JS got from here, null for any other. */
  fun own(path: String?): File? = path?.let(::File)?.takeIf { it.isFile && it.canonicalFile.parentFile == dir.canonicalFile }

  /** A copy under the file's real name, which other apps show and tell the type by. Copies older than an hour go. */
  fun share(file: File, name: String): File = try {
    val old = System.currentTimeMillis() - 60 * 60 * 1000
    shared.listFiles().orEmpty().filter { it.lastModified() < old }.forEach { it.deleteRecursively() }
    val folder = File(shared, file.name).apply { mkdirs() }
    file.copyTo(File(folder, safeName(name)), overwrite = true).also { folder.setLastModified(System.currentTimeMillis()) }
  } catch (_: IOException) { throw LinkException(LinkError.FAILED) }

  fun wipe() {
    dir.deleteRecursively()
    shared.deleteRecursively()
  }

  private fun trim(newest: File) {
    var size = 0L
    val files = dir.listFiles().orEmpty().map { it to it.lastModified() }.sortedByDescending { it.second }.map { it.first }
    for (file in listOf(newest) + (files - newest)) {
      size += file.length()
      if (size > maxBytes && file != newest) file.delete()
    }
  }

  /** A hash, because the path comes from outside and must not name a file. */
  private fun file(path: String) = File(dir, MessageDigest.getInstance("SHA-256").digest(path.toByteArray()).joinToString("") { "%02x".format(it) })
}

/** The bytes of a file as a request body; one shot like every other body, see [LinkHttp]. */
internal class FileBody(private val length: Long, private val input: InputStream) : RequestBody() {
  override fun contentType() = OCTETS
  override fun contentLength() = length
  override fun isOneShot() = true

  override fun writeTo(sink: BufferedSink) {
    val buffer = ByteArray(64 * 1024)
    var left = length
    while (left > 0) {
      val n = try { input.read(buffer, 0, minOf(left, buffer.size.toLong()).toInt()) } catch (_: IOException) { throw LocalFileException() }
      // Shorter than announced: the request cannot be completed any more.
      if (n < 0) throw LocalFileException()
      sink.write(buffer, 0, n)
      left -= n
    }
  }

  private companion object { val OCTETS = "application/octet-stream".toMediaType() }
}

/** A file picked on the phone. */
internal object PickedFile {
  /** Runs `use` with the file's length and content. `spare` is written only when the app that owns the file does not know its length. */
  suspend fun <T> read(context: Context, uri: String, max: Long, spare: File, use: suspend (Long, InputStream) -> T): T {
    val source = open(context, uri)
    try {
      if (source.length != AssetFileDescriptor.UNKNOWN_LENGTH) {
        if (source.length > max) throw LinkException(LinkError.FAILED)
        return source.createInputStream().use { use(source.length, it) }
      }
      try {
        source.createInputStream().use { if (!it.copyUpTo(max, spare)) throw LinkException(LinkError.FAILED) }
      } catch (_: IOException) { throw LinkException(LinkError.FAILED) }
      return spare.inputStream().use { use(spare.length(), it) }
    } finally {
      try { source.close() } catch (_: IOException) { /* Only read from. */ }
    }
  }

  /** Any exception: the file belongs to another app, which can throw what it likes, and the message could name the file. */
  private fun open(context: Context, uri: String): AssetFileDescriptor {
    val parsed = Uri.parse(uri)
    if (parsed.scheme != "content" && parsed.scheme != "file") throw LinkException(LinkError.FAILED)
    return try { context.contentResolver.openAssetFileDescriptor(parsed, "r") } catch (_: Exception) { null } ?: throw LinkException(LinkError.FAILED)
  }
}

/** False when there is more than `max`. A failed write is a [LocalFileException], a failed read stays what it is. */
internal fun InputStream.copyUpTo(max: Long, file: File): Boolean {
  val out = try { file.outputStream() } catch (_: IOException) { throw LocalFileException() }
  out.use {
    val buffer = ByteArray(64 * 1024)
    var size = 0L
    while (true) {
      val n = read(buffer)
      if (n < 0) return true
      size += n
      if (size > max) return false
      try { it.write(buffer, 0, n) } catch (_: IOException) { throw LocalFileException() }
    }
  }
}
