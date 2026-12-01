package com.openselena.libreget.androidbridge

import android.annotation.SuppressLint
import android.app.Activity
import android.webkit.CookieManager
import android.webkit.JavascriptInterface
import android.webkit.WebView
import android.webkit.WebViewClient
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.json.JSONObject

object WebViewApiBridge {
    private val mutex = Mutex()
    private val validPortalRegex = Regex("^[a-zA-Z0-9-]+$")
    private var apiWebView: WebView? = null
    private var currentPortal: String? = null
    private var pageReady: CompletableDeferred<Unit>? = null
    private val inflight = ConcurrentHashMap<String, CompletableDeferred<Result<String>>>()

    private class JsBridge {
        @JavascriptInterface
        fun onFetchResult(requestId: String, ok: Boolean, payload: String) {
            val deferred = inflight.remove(requestId) ?: return
            if (ok) {
                deferred.complete(Result.success(payload))
            } else {
                deferred.complete(Result.failure(RuntimeException(payload)))
            }
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    suspend fun get(activity: Activity, portalName: String, url: String): String = mutex.withLock {
        require(validPortalRegex.matches(portalName)) {
            "Invalid portal name: $portalName"
        }

        val ready = withContext(Dispatchers.Main) {
            ensurePortalWebView(activity, portalName)
        }
        withTimeout(20_000L) {
            ready.await()
        }

        val requestId = UUID.randomUUID().toString()
        val deferred = CompletableDeferred<Result<String>>()
        inflight[requestId] = deferred

        val js = """
            (function() {
                var reqId = ${JSONObject.quote(requestId)};
                var target = ${JSONObject.quote(url)};
                fetch(target, {
                    credentials: 'include',
                    headers: {
                        'Accept': 'application/json, text/plain, */*',
                        'X-Requested-With': 'XMLHttpRequest'
                    }
                })
                .then(function(r) { return r.text(); })
                .then(function(text) {
                    window.LibreGetApiBridge.onFetchResult(reqId, true, text);
                })
                .catch(function(err) {
                    var msg = (err && err.message) ? err.message : String(err);
                    window.LibreGetApiBridge.onFetchResult(reqId, false, msg);
                });
            })();
        """.trimIndent()

        withContext(Dispatchers.Main) {
            apiWebView?.evaluateJavascript(js, null)
                ?: deferred.complete(Result.failure(IllegalStateException("API WebView unavailable")))
        }

        val outcome = try {
            withTimeout(90_000L) {
                deferred.await()
            }
        } finally {
            inflight.remove(requestId)
        }
        return@withLock outcome.getOrThrow()
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun ensurePortalWebView(activity: Activity, portalName: String): CompletableDeferred<Unit> {
        val existing = apiWebView
        val existingReady = pageReady
        if (existing != null && currentPortal == portalName && existingReady != null) {
            return existingReady
        }

        existing?.destroy()
        val ready = CompletableDeferred<Unit>()
        pageReady = ready
        currentPortal = portalName

        val view = WebView(activity)
        CookieManager.getInstance().setAcceptCookie(true)
        CookieManager.getInstance().setAcceptThirdPartyCookies(view, true)
        view.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            userAgentString = userAgentString.replace("; wv", "")
        }
        view.addJavascriptInterface(JsBridge(), "LibreGetApiBridge")
        view.webViewClient = object : WebViewClient() {
            override fun onPageFinished(v: WebView?, url: String?) {
                super.onPageFinished(v, url)
                if (!ready.isCompleted) {
                    ready.complete(Unit)
                }
            }
        }
        apiWebView = view
        view.loadUrl("https://$portalName.udemy.com/")
        return ready
    }
}
