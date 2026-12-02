package com.openselena.libreget.androidbridge

import android.webkit.WebView
import java.lang.ref.WeakReference

data class ViewportInsetsDp(
    val top: Float = 0f,
    val bottom: Float = 0f,
    val imeBottom: Float = 0f,
)

object AndroidViewportBridge {
    @Volatile
    private var webViewRef: WeakReference<WebView>? = null

    @Volatile
    private var latestInsets = ViewportInsetsDp()

    @Volatile
    private var backHandler: ((WebView?) -> Unit)? = null

    fun attachWebView(webView: WebView) {
        webViewRef = WeakReference(webView)
        pushInsetsToWebView(webView, latestInsets)
    }

    fun updateInsets(topDp: Float, bottomDp: Float, imeBottomDp: Float) {
        val next = ViewportInsetsDp(
            top = topDp.coerceAtLeast(0f),
            bottom = bottomDp.coerceAtLeast(0f),
            imeBottom = imeBottomDp.coerceAtLeast(0f),
        )
        latestInsets = next
        webViewRef?.get()?.let { pushInsetsToWebView(it, next) }
    }

    fun currentInsets(): ViewportInsetsDp = latestInsets

    fun currentWebView(): WebView? = webViewRef?.get()

    private fun pushInsetsToWebView(webView: WebView, insets: ViewportInsetsDp) {
        val imeOpen = insets.imeBottom > 0f
        val js = """
            (function() {
              var r = document.documentElement;
              if (!r) return;
              r.style.setProperty('--android-top-inset', '${insets.top}px');
              r.style.setProperty('--android-bottom-inset', '${insets.bottom}px');
              r.style.setProperty('--android-ime-bottom', '${insets.imeBottom}px');
              if ($imeOpen) {
                r.setAttribute('data-ime-open', '1');
              } else {
                r.removeAttribute('data-ime-open');
              }
            })();
        """.trimIndent()
        webView.post {
            try {
                webView.evaluateJavascript(js, null)
            } catch (_: Throwable) {
            }
        }
    }

    fun dispatchBackToWebView(onUnhandled: () -> Unit) {
        val webView = webViewRef?.get()
        if (webView == null) {
            onUnhandled()
            return
        }
        webView.post {
            try {
                webView.evaluateJavascript(
                    "(function(){ try { return window.__LIBREGET_HANDLE_ANDROID_BACK__ ? Boolean(window.__LIBREGET_HANDLE_ANDROID_BACK__()) : false; } catch(e) { return false; } })()",
                ) { result ->
                    if (result == "true") {
                        return@evaluateJavascript
                    }
                    if (webView.canGoBack()) {
                        webView.goBack()
                    } else {
                        onUnhandled()
                    }
                }
            } catch (_: Throwable) {
                onUnhandled()
            }
        }
    }
}
