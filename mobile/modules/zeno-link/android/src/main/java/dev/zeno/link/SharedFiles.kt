package dev.zeno.link

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import java.io.File

/** A class of its own: other libraries declare providers too, and the manifest knows each class only once. */
class SharedFileProvider : FileProvider()

/** Hands a file to another app, which may read this one file only. False when no app takes it. */
internal object SharedFiles {
  fun view(context: Context, file: File): Boolean =
    start(context, Intent(Intent.ACTION_VIEW).setDataAndType(address(context, file), type(file)))

  fun send(context: Context, file: File): Boolean {
    val uri = address(context, file)
    val intent = Intent(Intent.ACTION_SEND).setType(type(file)).putExtra(Intent.EXTRA_STREAM, uri)
    // The chooser passes the permission on only for what is in the clip.
    intent.clipData = ClipData.newRawUri(null, uri)
    return start(context, Intent.createChooser(intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION), null))
  }

  private fun address(context: Context, file: File): Uri = FileProvider.getUriForFile(context, "${context.packageName}.zeno.files", file)
  private fun type(file: File) = mimeType(file.name) { MimeTypeMap.getSingleton().getMimeTypeFromExtension(it) }

  private fun start(context: Context, intent: Intent): Boolean {
    intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    if (context !is Activity) intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    return try {
      context.startActivity(intent)
      true
    } catch (_: ActivityNotFoundException) { false } catch (_: SecurityException) { false }
  }
}

private val UNSAFE = Regex("""[\p{Cc}\p{Cf}\u2028\u2029/\\:*?"<>|]""")
private const val MAX_STEM = 60

/** A file name for the phone's storage; the end stays, it tells the type. */
internal fun safeName(name: String): String {
  val clean = name.substringAfterLast('/').substringAfterLast('\\').replace(UNSAFE, "").trim().trimStart('.')
  val end = clean.substringAfterLast('.', "").takeIf { it.length in 1..10 && it.length < clean.length - 1 }
  val stem = if (end == null) clean else clean.dropLast(end.length + 1)
  val short = stem.take(MAX_STEM).dropLastWhile { it.isHighSurrogate() }.ifBlank { "file" }
  return if (end == null) short else "$short.$end"
}

/** Android knows no app for most of these, or takes them for something else (`ts` is a video), but any text viewer can show them. */
private val TEXT = setOf("md", "markdown", "json", "yaml", "yml", "toml", "log", "ini", "tsv", "py", "js", "ts", "tsx", "jsx", "rs", "go", "java", "kt", "swift",
  "c", "h", "cpp", "hpp", "cs", "rb", "php", "sh", "sql", "vue", "css", "scss", "diff", "patch")

internal fun mimeType(name: String, known: (String) -> String?): String {
  val end = name.substringAfterLast('.', "").lowercase()
  return if (end in TEXT) "text/plain" else known(end) ?: "application/octet-stream"
}
