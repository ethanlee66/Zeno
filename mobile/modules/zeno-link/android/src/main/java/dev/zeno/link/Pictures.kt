package dev.zeno.link

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ImageDecoder
import android.net.Uri
import java.io.File

internal object Pictures {
  /** Reads anything Android can show (HEIC too), upright, at most `maxEdge` long, and writes a JPEG. */
  fun shrink(context: Context, uri: String, maxEdge: Int, out: File) {
    // Any exception: the file may belong to another app and hold anything.
    try {
      val picture = ImageDecoder.decodeBitmap(ImageDecoder.createSource(context.contentResolver, Uri.parse(uri))) { decoder, info, _ ->
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
        val (width, height) = fit(info.size.width, info.size.height, maxEdge)
        decoder.setTargetSize(width, height)
      }
      // JPEG has no transparency; without a ground it would turn black.
      val page = Bitmap.createBitmap(picture.width, picture.height, Bitmap.Config.ARGB_8888)
      Canvas(page).apply { drawColor(Color.WHITE) }.drawBitmap(picture, 0f, 0f, null)
      picture.recycle()
      val written = out.outputStream().use { page.compress(Bitmap.CompressFormat.JPEG, 85, it) }
      page.recycle()
      if (!written) throw LinkException(LinkError.FAILED)
    } catch (_: Exception) { throw LinkException(LinkError.FAILED) }
  }
}

internal fun fit(width: Int, height: Int, maxEdge: Int): Pair<Int, Int> {
  val longest = maxOf(width, height)
  if (longest <= maxEdge) return width to height
  fun scaled(edge: Int) = (edge.toLong() * maxEdge / longest).toInt().coerceAtLeast(1)
  return scaled(width) to scaled(height)
}
