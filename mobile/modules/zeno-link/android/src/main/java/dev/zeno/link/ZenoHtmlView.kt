package dev.zeno.link

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Color
import android.os.SystemClock
import android.view.MotionEvent
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import expo.modules.kotlin.AppContext
import expo.modules.kotlin.viewevent.EventDispatcher
import expo.modules.kotlin.views.ExpoView
import java.io.ByteArrayInputStream

/**
 * Sandboxed inline HTML renderer for agent pages (`zeno_show_html`).
 * Blocks all network and local file access, never leaves `about:blank`, and bridges only height,
 * `data-reply` drafts and external link confirmation requests back to JS. The page is not trusted: its script can call the
 * bridge at any time, so a reply or a link only counts right after the owner touched the page.
 */
@SuppressLint("SetJavaScriptEnabled")
class ZenoHtmlView(context: Context, appContext: AppContext) : ExpoView(context, appContext) {
  private val onHeight by EventDispatcher()
  private val onPickReply by EventDispatcher()
  private val onOpenLink by EventDispatcher()

  private var loadedDocument: String? = null
  private var touchedAt = 0L

  private val webView = WebView(context).apply {
    setBackgroundColor(Color.TRANSPARENT)
    isVerticalScrollBarEnabled = false
    isHorizontalScrollBarEnabled = false
    overScrollMode = OVER_SCROLL_NEVER

    settings.apply {
      javaScriptEnabled = true
      allowFileAccess = false
      allowContentAccess = false
      @Suppress("DEPRECATION")
      allowFileAccessFromFileURLs = false
      @Suppress("DEPRECATION")
      allowUniversalAccessFromFileURLs = false
      domStorageEnabled = false
      databaseEnabled = false
      setGeolocationEnabled(false)
      blockNetworkLoads = true
      blockNetworkImage = true
      mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
      setSupportMultipleWindows(false)
    }

    webViewClient = object : WebViewClient() {
      override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
        val scheme = request.url?.scheme?.lowercase() ?: ""
        if (scheme == "about" || scheme == "data") return null
        return WebResourceResponse("text/plain", "utf-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(ByteArray(0)))
      }

      override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
        val url = request.url?.toString() ?: return true
        if (url.startsWith("https://", ignoreCase = true) || url.startsWith("http://", ignoreCase = true)) {
          if (request.hasGesture() && ownerActed()) onOpenLink(mapOf("url" to url))
        }
        return true
      }
    }

    addJavascriptInterface(Bridge(), "ZenoBridge")
  }

  init {
    addView(webView, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
  }

  fun setDocument(document: String) {
    if (document == loadedDocument) return
    loadedDocument = document
    webView.loadDataWithBaseURL("about:blank", document, "text/html", "utf-8", null)
  }

  override fun dispatchTouchEvent(event: MotionEvent): Boolean {
    if (event.actionMasked == MotionEvent.ACTION_UP) touchedAt = SystemClock.uptimeMillis()
    return super.dispatchTouchEvent(event)
  }

  private fun ownerActed() = touchedAt > 0 && SystemClock.uptimeMillis() - touchedAt < TOUCH_COUNTS_MS

  /** A page left behind would keep its scripts and its memory. */
  fun destroy() {
    removeView(webView)
    webView.destroy()
  }

  private inner class Bridge {
    @JavascriptInterface
    fun post(type: String, value: String) {
      post {
        when (type) {
          "height" -> {
            val h = value.toDoubleOrNull()?.toInt() ?: return@post
            val clamped = h.coerceIn(MIN_HEIGHT, MAX_HEIGHT)
            onHeight(mapOf("height" to clamped))
          }
          "reply" -> {
            val text = value.trim().take(MAX_REPLY_CHARS)
            if (text.isNotEmpty() && ownerActed()) onPickReply(mapOf("text" to text))
          }
          "open" -> {
            val isWeb = value.startsWith("https://", ignoreCase = true) || value.startsWith("http://", ignoreCase = true)
            if (isWeb && ownerActed()) {
              onOpenLink(mapOf("url" to value))
            }
          }
        }
      }
    }
  }

  companion object {
    private const val MIN_HEIGHT = 40
    private const val MAX_HEIGHT = 20_000
    private const val MAX_REPLY_CHARS = 500
    private const val TOUCH_COUNTS_MS = 1000L
  }
}
