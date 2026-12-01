package com.openselena.libreget.androidbridge

import android.app.Activity
import android.content.Intent
import android.webkit.WebView
import androidx.activity.result.ActivityResult
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.util.concurrent.ConcurrentLinkedQueue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.json.JSONObject

@InvokeArg
class SetEventHandlerArgs {
    lateinit var handler: Channel
}

@InvokeArg
class ToolQueryArgs {
    var tool: String = ""
}

@InvokeArg
class ExecuteProcessArgs {
    var runId: String = ""
    var tool: String = ""
    var args: List<String> = emptyList()
    var streamOutput: Boolean = false
}

@InvokeArg
class CancelProcessArgs {
    var runId: String = ""
}

@InvokeArg
class ForegroundServiceArgs {
    var activeCount: Int = 0
    var avgPercent: Double = 0.0
    var totalSpeedBytesPerSec: Double = 0.0
    var activeTitle: String? = null
}

@InvokeArg
class MediaStoreExportArgs {
    var sourcePath: String = ""
    var title: String = ""
    var platform: String = ""
}

@InvokeArg
class AuthWebViewArgs {
    var url: String = ""
    var title: String = ""
    var cookieDomains: List<String> = emptyList()
    var successUrlContains: String? = null
    var waitForCookie: String? = null
    var initializationScript: String? = null
    var userAgent: String? = null
    var timeoutSecs: Long? = null
}

@InvokeArg
class UdemyApiGetArgs {
    var portalName: String = ""
    var url: String = ""
}

@TauriPlugin
class LibreGetAndroidPlugin(private val activity: Activity) : Plugin(activity) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    @Volatile
    private var eventChannel: Channel? = null
    private val pendingShareUrls = ConcurrentLinkedQueue<String>()

    override fun load(webView: WebView) {
        super.load(webView)
        scope.launch {
            ProcessRunner.ensureInitialized(activity.applicationContext)
        }
        captureShareIntent(activity.intent, consumeExtra = true)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        captureShareIntent(intent, consumeExtra = true)
    }

    @Command
    fun setEventHandler(invoke: Invoke) {
        val args = invoke.parseArgs(SetEventHandlerArgs::class.java)
        eventChannel = args.handler
        invoke.resolve()
    }

    @Command
    fun drainPendingShares(invoke: Invoke) {
        val arr = JSArray()
        while (true) {
            val next = pendingShareUrls.poll() ?: break
            arr.put(next)
        }
        val ret = JSObject().apply {
            put("urls", arr)
        }
        invoke.resolve(ret)
    }

    @Command
    fun getRuntimeCapabilities(invoke: Invoke) {
        scope.launch {
            val caps = ProcessRunner.capabilities(activity.applicationContext)
            val ret = JSObject().apply {
                put("ytdlpReady", caps.ytdlpReady)
                put("ffmpegReady", caps.ffmpegReady)
                put("ffprobeReady", caps.ffprobeReady)
                put("extractNativeLibs", caps.extractNativeLibs)
                put("apiLevel", caps.apiLevel)
            }
            invoke.resolve(ret)
        }
    }

    @Command
    fun isToolAvailable(invoke: Invoke) {
        val args = invoke.parseArgs(ToolQueryArgs::class.java)
        scope.launch {
            val available = ProcessRunner.isToolAvailable(activity.applicationContext, args.tool)
            val ret = JSObject().apply {
                put("available", available)
            }
            invoke.resolve(ret)
        }
    }

    @Command
    fun getToolVersion(invoke: Invoke) {
        val args = invoke.parseArgs(ToolQueryArgs::class.java)
        scope.launch {
            val version = ProcessRunner.getToolVersion(activity.applicationContext, args.tool)
            val ret = JSObject().apply {
                if (version != null) {
                    put("version", version)
                } else {
                    put("version", JSONObject.NULL)
                }
            }
            invoke.resolve(ret)
        }
    }

    @Command
    fun executeProcess(invoke: Invoke) {
        val args = invoke.parseArgs(ExecuteProcessArgs::class.java)
        scope.launch {
            val channel = if (args.streamOutput) eventChannel else null
            val result = ProcessRunner.execute(
                context = activity.applicationContext,
                runId = args.runId,
                tool = args.tool,
                args = args.args,
                onLine = if (channel != null) {
                    { stream, line ->
                        channel.send(
                            JSObject().apply {
                                put("type", "processOutput")
                                put("runId", args.runId)
                                put("stream", stream)
                                put("line", line)
                            },
                        )
                    }
                } else {
                    null
                },
            )

            val ret = JSObject().apply {
                put("success", result.success)
                if (result.exitCode != null) {
                    put("exitCode", result.exitCode)
                } else {
                    put("exitCode", JSONObject.NULL)
                }
                put("stdout", result.stdout)
                put("stderr", result.stderr)
                put("cancelled", result.cancelled)
            }
            invoke.resolve(ret)
        }
    }

    @Command
    fun cancelProcess(invoke: Invoke) {
        val args = invoke.parseArgs(CancelProcessArgs::class.java)
        ProcessRunner.cancel(args.runId)
        invoke.resolve()
    }

    @Command
    fun updateForegroundService(invoke: Invoke) {
        val args = invoke.parseArgs(ForegroundServiceArgs::class.java)
        DownloadForegroundService.sync(
            context = activity.applicationContext,
            activeCount = args.activeCount,
            avgPercent = args.avgPercent,
            speedBps = args.totalSpeedBytesPerSec,
            activeTitle = args.activeTitle,
        )
        invoke.resolve()
    }

    @Command
    fun exportToMediaStore(invoke: Invoke) {
        val args = invoke.parseArgs(MediaStoreExportArgs::class.java)
        scope.launch {
            val exported = MediaStoreExporter.export(
                context = activity.applicationContext,
                sourcePath = args.sourcePath,
                title = args.title,
            )
            val ret = JSObject().apply {
                if (exported.exportedPath != null) put("exportedPath", exported.exportedPath)
                if (exported.contentUri != null) put("contentUri", exported.contentUri)
                if (exported.mimeType != null) put("mimeType", exported.mimeType)
            }
            invoke.resolve(ret)
        }
    }

    @Command
    fun openAuthWebView(invoke: Invoke) {
        val args = invoke.parseArgs(AuthWebViewArgs::class.java)
        val intent = Intent(activity, AuthWebViewActivity::class.java).apply {
            putExtra(AuthWebViewActivity.EXTRA_URL, args.url)
            putExtra(AuthWebViewActivity.EXTRA_TITLE, args.title)
            putStringArrayListExtra(AuthWebViewActivity.EXTRA_COOKIE_DOMAINS, ArrayList(args.cookieDomains))
            putExtra(AuthWebViewActivity.EXTRA_SUCCESS_URL_CONTAINS, args.successUrlContains)
            putExtra(AuthWebViewActivity.EXTRA_WAIT_FOR_COOKIE, args.waitForCookie)
            putExtra(AuthWebViewActivity.EXTRA_INIT_SCRIPT, args.initializationScript)
            putExtra(AuthWebViewActivity.EXTRA_USER_AGENT, args.userAgent)
            putExtra(AuthWebViewActivity.EXTRA_TIMEOUT_SECS, args.timeoutSecs ?: 600L)
        }
        startActivityForResult(invoke, intent, "authWebViewResult")
    }

    @ActivityCallback
    fun authWebViewResult(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode == Activity.RESULT_OK) {
            val jsonStr = result.data?.getStringExtra(AuthWebViewActivity.EXTRA_RESULT_JSON)
            if (!jsonStr.isNullOrBlank()) {
                try {
                    invoke.resolve(JSObject(jsonStr))
                    return
                } catch (e: Throwable) {
                    invoke.reject("Invalid auth webview payload: ${e.message}")
                    return
                }
            }
            invoke.reject("Auth webview returned empty result")
        } else {
            invoke.reject("Login cancelled by user")
        }
    }

    @Command
    fun udemyApiGet(invoke: Invoke) {
        val args = invoke.parseArgs(UdemyApiGetArgs::class.java)
        scope.launch {
            try {
                val body = WebViewApiBridge.get(activity, args.portalName, args.url)
                invoke.resolve(JSObject().apply { put("body", body) })
            } catch (e: Throwable) {
                invoke.reject(e.message ?: "Udemy WebView request failed")
            }
        }
    }

    private fun captureShareIntent(intent: Intent?, consumeExtra: Boolean) {
        if (intent == null) return
        val action = intent.action ?: return
        if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) return

        val extracted = ArrayList<String>()
        if (action == Intent.ACTION_SEND) {
            extractUrl(intent.getStringExtra(Intent.EXTRA_TEXT))?.let { extracted.add(it) }
            if (consumeExtra) intent.removeExtra(Intent.EXTRA_TEXT)
        } else {
            val list = intent.getCharSequenceArrayListExtra(Intent.EXTRA_TEXT)
            if (list != null) {
                for (item in list) {
                    extractUrl(item?.toString())?.let { extracted.add(it) }
                }
            }
            if (consumeExtra) intent.removeExtra(Intent.EXTRA_TEXT)
        }

        if (consumeExtra) {
            intent.action = null
        }

        val ch = eventChannel
        for (url in extracted) {
            if (ch != null) {
                ch.send(
                    JSObject().apply {
                        put("type", "share")
                        put("url", url)
                    },
                )
            } else {
                pendingShareUrls.add(url)
            }
        }
    }

    private fun extractUrl(raw: String?): String? {
        val trimmed = raw?.trim().orEmpty()
        if (trimmed.isEmpty()) return null
        if (trimmed.startsWith("magnet:") || trimmed.startsWith("p2p:")) {
            return trimmed
        }
        val trimChars = charArrayOf('<', '>', '"', '\'', '(', ')', ',', ';')
        for (token in trimmed.split(Regex("\\s+"))) {
            val candidate = token.trim(*trimChars)
            if (
                candidate.startsWith("https://") ||
                candidate.startsWith("http://") ||
                candidate.startsWith("libreget://") ||
                candidate.startsWith("magnet:")
            ) {
                return candidate
            }
        }
        return null
    }
}
