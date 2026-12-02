package com.openselena.libreget.androidbridge

import android.Manifest
import android.app.Activity
import android.app.DownloadManager
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.provider.DocumentsContract
import android.provider.Settings
import android.util.Base64
import android.view.ContextThemeWrapper
import android.webkit.WebView
import androidx.activity.result.ActivityResult
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import com.google.android.material.color.DynamicColors
import com.google.android.material.color.MaterialColors
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.util.Locale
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
    var preventSleep: Boolean = true
}

@InvokeArg
class MediaStoreExportArgs {
    var sourcePath: String = ""
    var title: String = ""
    var platform: String = ""
    var destinationUri: String? = null
    var organizeByPlatform: Boolean = false
}

@InvokeArg
class ImportPickedFileArgs {
    var multiple: Boolean = false
    var extensions: List<String> = emptyList()
}

@InvokeArg
class SaveDocumentArgs {
    var defaultName: String = "export"
    var mimeType: String? = null
}

@InvokeArg
class PathOrUriArgs {
    var path: String = ""
}

@InvokeArg
class WriteContentUriArgs {
    var uri: String = ""
    var dataBase64: String = ""
}

@InvokeArg
class ContentUriArgs {
    var uri: String = ""
}

@InvokeArg
class ReadContentUriChunkArgs {
    var uri: String = ""
    var offset: Long = 0
    var length: Int = 65536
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
    var incognito: Boolean = false
}

@InvokeArg
class DynamicThemeArgs {
    var dark: Boolean? = null
}

@InvokeArg
class QuickShareArgs {
    var enabled: Boolean = false
}

@InvokeArg
class UdemyApiGetArgs {
    var portalName: String = ""
    var url: String = ""
}

@InvokeArg
class InstallApkArgs {
    var apkPath: String = ""
}

@InvokeArg
class UpdateYtdlpArgs {
    var channel: String? = null
}

@TauriPlugin(
    permissions = [
        Permission(
            alias = "notifications",
            strings = [Manifest.permission.POST_NOTIFICATIONS],
        ),
        Permission(
            alias = "legacyStorage",
            strings = [Manifest.permission.WRITE_EXTERNAL_STORAGE],
        ),
    ],
)
class LibreGetAndroidPlugin(private val activity: Activity) : Plugin(activity) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    @Volatile
    private var eventChannel: Channel? = null
    @Volatile
    private var lastRuntimeCaps: BridgeCapabilities? = null
    private val pendingShares = ConcurrentLinkedQueue<SharedUrlPayload>()
    private val pendingServiceActions = ConcurrentLinkedQueue<String>()

    override fun load(webView: WebView) {
        super.load(webView)
        AndroidViewportBridge.attachWebView(webView)
        ShareIntentBridge.registerDispatcher { items ->
            val ch = eventChannel ?: return@registerDispatcher false
            for (item in items) {
                ch.send(
                    JSObject().apply {
                        put("type", "share")
                        put("url", item.url)
                        put("mode", item.mode)
                    },
                )
            }
            true
        }
        ServiceActionBridge.setListener { action ->
            val ch = eventChannel
            if (ch != null) {
                ch.send(
                    JSObject().apply {
                        put("type", "serviceAction")
                        put("action", action)
                    },
                )
            } else {
                pendingServiceActions.add(action)
            }
        }
        scope.launch {
            val appCtx = activity.applicationContext
            val caps = ProcessRunner.capabilities(appCtx)
            lastRuntimeCaps = caps
            eventChannel?.let { ch ->
                ch.send(buildCapabilitiesJson(appCtx, caps, typeTag = "runtimeInitialized"))
            }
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
        lastRuntimeCaps?.let { caps ->
            args.handler.send(buildCapabilitiesJson(activity.applicationContext, caps, typeTag = "runtimeInitialized"))
        }
        while (true) {
            val action = pendingServiceActions.poll() ?: break
            args.handler.send(
                JSObject().apply {
                    put("type", "serviceAction")
                    put("action", action)
                },
            )
        }
        invoke.resolve()
    }

    @Command
    fun drainPendingShares(invoke: Invoke) {
        val urls = JSArray()
        val items = JSArray()
        while (true) {
            val next = pendingShares.poll() ?: break
            urls.put(next.url)
            items.put(
                JSObject().apply {
                    put("url", next.url)
                    put("mode", next.mode)
                },
            )
        }
        val ret = JSObject().apply {
            put("urls", urls)
            put("items", items)
        }
        invoke.resolve(ret)
    }

    @Command
    fun getDynamicThemePalette(invoke: Invoke) {
        val args = invoke.parseArgs(DynamicThemeArgs::class.java)
        val systemDark = (activity.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
            Configuration.UI_MODE_NIGHT_YES
        val isDark = args.dark ?: systemDark
        val supported = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && DynamicColors.isDynamicColorAvailable()
        if (!supported) {
            invoke.resolve(
                JSObject().apply {
                    put("supported", false)
                    put("dark", isDark)
                    put("palette", JSObject())
                },
            )
            return
        }

        val config = Configuration(activity.resources.configuration).apply {
            uiMode = (uiMode and Configuration.UI_MODE_NIGHT_MASK.inv()) or
                if (isDark) Configuration.UI_MODE_NIGHT_YES else Configuration.UI_MODE_NIGHT_NO
        }
        val themedBase = ContextThemeWrapper(
            activity.createConfigurationContext(config),
            com.google.android.material.R.style.Theme_Material3_DayNight_NoActionBar,
        )
        val dynCtx = DynamicColors.wrapContextIfAvailable(themedBase)

        fun colorHex(attr: Int, fallback: Int): String {
            val color = MaterialColors.getColor(dynCtx, attr, fallback)
            return String.format(Locale.US, "#%06X", color and 0xFFFFFF)
        }

        val primaryColor = colorHex(
            com.google.android.material.R.attr.colorPrimary,
            if (isDark) Color.parseColor("#FF9D24") else Color.parseColor("#E07A00"),
        )
        val onPrimaryColor = colorHex(
            com.google.android.material.R.attr.colorOnPrimary,
            if (isDark) Color.parseColor("#1B1B1D") else Color.WHITE,
        )
        val surfaceColor = colorHex(
            com.google.android.material.R.attr.colorSurface,
            if (isDark) Color.parseColor("#141318") else Color.parseColor("#FAF8FF"),
        )
        val surfaceLowest = colorHex(
            com.google.android.material.R.attr.colorSurfaceContainerLowest,
            if (isDark) Color.parseColor("#0F0E13") else Color.WHITE,
        )
        val surfaceLow = colorHex(
            com.google.android.material.R.attr.colorSurfaceContainerLow,
            if (isDark) Color.parseColor("#1B1A1F") else Color.parseColor("#F4F2FA"),
        )
        val surfaceContainer = colorHex(
            com.google.android.material.R.attr.colorSurfaceContainer,
            if (isDark) Color.parseColor("#211F26") else Color.parseColor("#EEEDF4"),
        )
        val surfaceHigh = colorHex(
            com.google.android.material.R.attr.colorSurfaceContainerHigh,
            if (isDark) Color.parseColor("#2B2930") else Color.parseColor("#E8E7EF"),
        )
        val onSurface = colorHex(
            com.google.android.material.R.attr.colorOnSurface,
            if (isDark) Color.parseColor("#E6E1E5") else Color.parseColor("#1C1B1F"),
        )
        val onSurfaceVariant = colorHex(
            com.google.android.material.R.attr.colorOnSurfaceVariant,
            if (isDark) Color.parseColor("#CAC4D0") else Color.parseColor("#49454F"),
        )
        val outlineVariant = colorHex(
            com.google.android.material.R.attr.colorOutlineVariant,
            if (isDark) Color.parseColor("#49454F") else Color.parseColor("#CAC4D0"),
        )

        val palette = JSObject().apply {
            put("--primary", surfaceColor)
            put("--pane", surfaceLowest)
            put("--sidebar-bg", surfaceLow)
            put("--surface-src", surfaceContainer)
            put("--surface-hi-src", surfaceHigh)
            put("--popup-bg", surfaceHigh)
            put("--secondary", onSurface)
            put("--tertiary", onSurfaceVariant)
            put("--content-border", outlineVariant)
            put("--accent", primaryColor)
            put("--accent-text", primaryColor)
            put("--cta", primaryColor)
            put("--on-cta", onPrimaryColor)
        }
        invoke.resolve(
            JSObject().apply {
                put("supported", true)
                put("dark", isDark)
                put("palette", palette)
            },
        )
    }

    @Command
    fun getQuickShareEnabled(invoke: Invoke) {
        val appCtx = activity.applicationContext
        val component = ComponentName(appCtx.packageName, "${appCtx.packageName}.QuickDownloadAlias")
        val state = appCtx.packageManager.getComponentEnabledSetting(component)
        val enabled = state == PackageManager.COMPONENT_ENABLED_STATE_ENABLED
        invoke.resolve(JSObject().apply { put("enabled", enabled) })
    }

    @Command
    fun setQuickShareEnabled(invoke: Invoke) {
        val args = invoke.parseArgs(QuickShareArgs::class.java)
        val appCtx = activity.applicationContext
        val component = ComponentName(appCtx.packageName, "${appCtx.packageName}.QuickDownloadAlias")
        val newState = if (args.enabled) {
            PackageManager.COMPONENT_ENABLED_STATE_ENABLED
        } else {
            PackageManager.COMPONENT_ENABLED_STATE_DISABLED
        }
        appCtx.packageManager.setComponentEnabledSetting(component, newState, PackageManager.DONT_KILL_APP)
        invoke.resolve(JSObject().apply { put("enabled", args.enabled) })
    }

    @Command
    fun getAppPermissions(invoke: Invoke) {
        invoke.resolve(buildPermissionsJson())
    }

    @Command
    fun requestNotificationPermission(invoke: Invoke) {
        val appCtx = activity.applicationContext
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            invoke.resolve(buildPermissionsJson())
            return
        }
        if (ContextCompat.checkSelfPermission(appCtx, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) {
            invoke.resolve(buildPermissionsJson())
            return
        }
        requestPermissionForAlias("notifications", invoke, "notificationPermissionResult")
    }

    @PermissionCallback
    fun notificationPermissionResult(invoke: Invoke) {
        invoke.resolve(buildPermissionsJson())
    }

    @Command
    fun requestStoragePermission(invoke: Invoke) {
        val appCtx = activity.applicationContext
        if (Build.VERSION.SDK_INT > Build.VERSION_CODES.P) {
            invoke.resolve(buildPermissionsJson())
            return
        }
        if (ContextCompat.checkSelfPermission(appCtx, Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED) {
            invoke.resolve(buildPermissionsJson())
            return
        }
        requestPermissionForAlias("legacyStorage", invoke, "storagePermissionResult")
    }

    @PermissionCallback
    fun storagePermissionResult(invoke: Invoke) {
        invoke.resolve(buildPermissionsJson())
    }

    @Command
    fun openAppSettings(invoke: Invoke) {
        val appCtx = activity.applicationContext
        try {
            val intent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
                    putExtra(Settings.EXTRA_APP_PACKAGE, appCtx.packageName)
                }
            } else {
                Intent(
                    Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    Uri.fromParts("package", appCtx.packageName, null),
                )
            }
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            activity.startActivity(intent)
            invoke.resolve()
        } catch (_: Throwable) {
            try {
                val fallback = Intent(
                    Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    Uri.fromParts("package", appCtx.packageName, null),
                ).apply { addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) }
                activity.startActivity(fallback)
                invoke.resolve()
            } catch (e: Throwable) {
                invoke.reject("Failed to open app settings: ${e.message}")
            }
        }
    }

    @Command
    fun pickSafDirectory(invoke: Invoke) {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
            addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION or
                    Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
                    Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION or
                    Intent.FLAG_GRANT_PREFIX_URI_PERMISSION,
            )
        }
        startActivityForResult(invoke, intent, "safDirectoryResult")
    }

    @ActivityCallback
    fun safDirectoryResult(invoke: Invoke, result: ActivityResult) {
        val uri = if (result.resultCode == Activity.RESULT_OK) result.data?.data else null
        if (uri == null) {
            invoke.resolve(
                JSObject().apply {
                    put("cancelled", true)
                },
            )
            return
        }

        val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        try {
            activity.contentResolver.takePersistableUriPermission(uri, flags)
        } catch (_: Throwable) {
        }

        val displayName = UriContentUtils.resolveTreeDisplayName(activity.applicationContext, uri)
        invoke.resolve(
            JSObject().apply {
                put("cancelled", false)
                put("uri", uri.toString())
                put("displayName", displayName)
            },
        )
    }

    @Command
    fun importPickedFile(invoke: Invoke) {
        val args = invoke.parseArgs(ImportPickedFileArgs::class.java)
        val mimeTypes = UriContentUtils.buildMimeTypesForFilters(args.extensions)
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            if (mimeTypes.size == 1) {
                type = mimeTypes[0]
            } else {
                type = "*/*"
                putExtra(Intent.EXTRA_MIME_TYPES, mimeTypes)
            }
            if (args.multiple) {
                putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
            }
        }
        startActivityForResult(invoke, intent, "importFileResult")
    }

    @ActivityCallback
    fun importFileResult(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode != Activity.RESULT_OK || result.data == null) {
            invoke.resolve(
                JSObject().apply {
                    put("cancelled", true)
                    put("files", JSArray())
                },
            )
            return
        }

        val uris = ArrayList<Uri>()
        val data = result.data
        val clip = data?.clipData
        if (clip != null && clip.itemCount > 0) {
            for (i in 0 until clip.itemCount) {
                clip.getItemAt(i)?.uri?.let { uris.add(it) }
            }
        } else {
            data?.data?.let { uris.add(it) }
        }

        if (uris.isEmpty()) {
            invoke.resolve(
                JSObject().apply {
                    put("cancelled", true)
                    put("files", JSArray())
                },
            )
            return
        }

        scope.launch {
            val appCtx = activity.applicationContext
            val arr = JSArray()
            for (uri in uris) {
                try {
                    val entry = UriContentUtils.copyUriToSandbox(appCtx, uri)
                    if (entry != null) {
                        arr.put(
                            JSObject().apply {
                                put("path", entry.path)
                                put("displayName", entry.displayName)
                            },
                        )
                    }
                } catch (_: Throwable) {
                }
            }
            invoke.resolve(
                JSObject().apply {
                    put("cancelled", false)
                    put("files", arr)
                },
            )
        }
    }

    @Command
    fun saveDocument(invoke: Invoke) {
        val args = invoke.parseArgs(SaveDocumentArgs::class.java)
        val fileName = args.defaultName.trim().ifEmpty { "export" }
        val mime = args.mimeType?.trim()?.takeIf { it.isNotEmpty() } ?: run {
            val ext = File(fileName).extension.trim()
            if (ext.isNotEmpty()) {
                UriContentUtils.buildMimeTypesForFilters(listOf(ext)).firstOrNull() ?: "application/octet-stream"
            } else {
                "application/octet-stream"
            }
        }
        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = mime
            putExtra(Intent.EXTRA_TITLE, fileName)
            addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION or Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        startActivityForResult(invoke, intent, "saveDocumentResult")
    }

    @ActivityCallback
    fun saveDocumentResult(invoke: Invoke, result: ActivityResult) {
        val uri = if (result.resultCode == Activity.RESULT_OK) result.data?.data else null
        if (uri == null) {
            invoke.resolve(
                JSObject().apply {
                    put("cancelled", true)
                },
            )
            return
        }
        try {
            activity.contentResolver.takePersistableUriPermission(
                uri,
                Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
            )
        } catch (_: Throwable) {
        }
        invoke.resolve(
            JSObject().apply {
                put("cancelled", false)
                put("uri", uri.toString())
            },
        )
    }

    @Command
    fun openPathDefault(invoke: Invoke) {
        val args = invoke.parseArgs(PathOrUriArgs::class.java)
        val appCtx = activity.applicationContext
        val raw = args.path.trim()
        if (raw.startsWith("media://", ignoreCase = true)) {
            if (launchDownloadsView()) {
                invoke.resolve()
            } else {
                invoke.reject("No file manager available to open Downloads")
            }
            return
        }

        val resolved = UriContentUtils.resolveUriForPathOrContent(appCtx, raw)
        if (resolved == null) {
            invoke.reject("Target file or folder no longer exists")
            return
        }

        val (uri, mime) = resolved
        val viewIntent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, mime)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        try {
            activity.startActivity(viewIntent)
            invoke.resolve()
        } catch (_: ActivityNotFoundException) {
            try {
                val fallbackIntent = Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(uri, "*/*")
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                activity.startActivity(fallbackIntent)
                invoke.resolve()
            } catch (_: Throwable) {
                invoke.reject("No Android app available to open this item")
            }
        } catch (e: Throwable) {
            invoke.reject("Failed to open item: ${e.message}")
        }
    }

    @Command
    fun revealFile(invoke: Invoke) {
        val args = invoke.parseArgs(PathOrUriArgs::class.java)
        val appCtx = activity.applicationContext
        val raw = args.path.trim()
        if (raw.startsWith("media://", ignoreCase = true) || raw.isEmpty()) {
            if (launchDownloadsView()) {
                invoke.resolve()
            } else {
                invoke.reject("No file manager available to open Downloads")
            }
            return
        }

        val resolved = UriContentUtils.resolveUriForPathOrContent(appCtx, raw)
        if (resolved == null) {
            invoke.reject("Target file or folder no longer exists")
            return
        }

        val (uri, mime) = resolved
        if (mime == DocumentsContract.Document.MIME_TYPE_DIR) {
            val viewDirIntent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, mime)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            try {
                activity.startActivity(viewDirIntent)
                invoke.resolve()
                return
            } catch (_: Throwable) {
                if (launchDownloadsView()) {
                    invoke.resolve()
                    return
                }
            }
        }

        try {
            val shareIntent = Intent(Intent.ACTION_SEND).apply {
                type = mime
                putExtra(Intent.EXTRA_STREAM, uri)
                clipData = ClipData.newRawUri("", uri)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            val chooser = Intent.createChooser(shareIntent, null).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            activity.startActivity(chooser)
            invoke.resolve()
        } catch (e: Throwable) {
            invoke.reject("Failed to share/reveal item: ${e.message}")
        }
    }

    @Command
    fun writeContentUri(invoke: Invoke) {
        val args = invoke.parseArgs(WriteContentUriArgs::class.java)
        scope.launch {
            try {
                val bytes = Base64.decode(args.dataBase64, Base64.DEFAULT)
                val ok = UriContentUtils.writeContentUri(activity.applicationContext, args.uri, bytes)
                if (ok) {
                    invoke.resolve()
                } else {
                    invoke.reject("Failed to open output stream for selected destination")
                }
            } catch (e: Throwable) {
                invoke.reject("Failed to write destination file: ${e.message}")
            }
        }
    }

    @Command
    fun statContentUri(invoke: Invoke) {
        val args = invoke.parseArgs(ContentUriArgs::class.java)
        scope.launch {
            val stat = UriContentUtils.statContentUri(activity.applicationContext, args.uri)
            invoke.resolve(
                JSObject().apply {
                    put("found", stat != null)
                    put("size", stat?.size ?: 0L)
                    put("mimeType", stat?.mimeType ?: "application/octet-stream")
                    if (stat?.displayName != null) {
                        put("displayName", stat.displayName)
                    }
                },
            )
        }
    }

    @Command
    fun readContentUriChunk(invoke: Invoke) {
        val args = invoke.parseArgs(ReadContentUriChunkArgs::class.java)
        scope.launch {
            val clampedLen = args.length.coerceIn(0, 1024 * 1024)
            val bytes = UriContentUtils.readContentUriChunk(
                activity.applicationContext,
                args.uri,
                args.offset,
                clampedLen,
            )
            invoke.resolve(
                JSObject().apply {
                    put("ok", bytes != null)
                    put(
                        "dataBase64",
                        if (bytes != null && bytes.isNotEmpty()) {
                            Base64.encodeToString(bytes, Base64.NO_WRAP)
                        } else {
                            ""
                        },
                    )
                },
            )
        }
    }

    @Command
    fun getViewportInsets(invoke: Invoke) {
        val insets = AndroidViewportBridge.currentInsets()
        invoke.resolve(
            JSObject().apply {
                put("top", insets.top.toDouble())
                put("bottom", insets.bottom.toDouble())
                put("imeBottom", insets.imeBottom.toDouble())
            },
        )
    }

    private fun launchDownloadsView(): Boolean {
        return try {
            val intent = Intent(DownloadManager.ACTION_VIEW_DOWNLOADS).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            activity.startActivity(intent)
            true
        } catch (_: Throwable) {
            false
        }
    }

    private fun permissionStateString(alias: String): String {
        val raw = try {
            getPermissionState(alias)?.toString()?.trim()?.lowercase(Locale.ROOT)
        } catch (_: Throwable) {
            null
        }
        return when (raw) {
            "granted" -> "granted"
            "denied" -> "denied"
            "prompt-with-rationale", "prompt_with_rationale" -> "prompt-with-rationale"
            else -> "prompt"
        }
    }

    private fun buildPermissionsJson(): JSObject {
        val appCtx = activity.applicationContext
        val needsNotifications = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU
        val needsLegacyStorage = Build.VERSION.SDK_INT <= Build.VERSION_CODES.P
        val notificationsEnabled = try {
            NotificationManagerCompat.from(appCtx).areNotificationsEnabled()
        } catch (_: Throwable) {
            true
        }

        val notifState = if (!needsNotifications) {
            if (notificationsEnabled) "granted" else "denied"
        } else if (
            ContextCompat.checkSelfPermission(appCtx, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
        ) {
            "granted"
        } else {
            permissionStateString("notifications")
        }

        val storageState = if (!needsLegacyStorage) {
            "granted"
        } else if (
            ContextCompat.checkSelfPermission(appCtx, Manifest.permission.WRITE_EXTERNAL_STORAGE) ==
            PackageManager.PERMISSION_GRANTED
        ) {
            "granted"
        } else {
            permissionStateString("legacyStorage")
        }

        return JSObject().apply {
            put("notifications", notifState)
            put("legacyStorage", storageState)
            put("needsNotificationsPermission", needsNotifications)
            put("needsLegacyStorage", needsLegacyStorage)
            put("notificationsEnabled", notificationsEnabled)
        }
    }

    private fun buildCapabilitiesJson(
        appCtx: Context,
        caps: BridgeCapabilities,
        typeTag: String? = null,
    ): JSObject {
        val supportedAbisArr = JSArray().apply {
            for (abi in Build.SUPPORTED_ABIS) {
                put(abi)
            }
        }
        return JSObject().apply {
            if (typeTag != null) {
                put("type", typeTag)
            }
            put("ytdlpReady", caps.ytdlpReady)
            put("ffmpegReady", caps.ffmpegReady)
            put("ffprobeReady", caps.ffprobeReady)
            put("quickjsReady", caps.quickjsReady)
            put("gallerydlReady", caps.gallerydlReady)
            put("extractNativeLibs", caps.extractNativeLibs)
            put("apiLevel", caps.apiLevel)
            put("primaryAbi", Build.SUPPORTED_ABIS.firstOrNull().orEmpty())
            put("supportedAbis", supportedAbisArr)
            put("isPlayStoreInstall", isPlayStoreInstall(appCtx))
            if (caps.ytdlpError != null) put("ytdlpError", caps.ytdlpError)
            if (caps.ffmpegError != null) put("ffmpegError", caps.ffmpegError)
            if (caps.gallerydlError != null) put("gallerydlError", caps.gallerydlError)
            if (caps.ytdlpVersion != null) put("ytdlpVersion", caps.ytdlpVersion)
            if (caps.ffmpegVersion != null) put("ffmpegVersion", caps.ffmpegVersion)
            if (caps.gallerydlVersion != null) put("gallerydlVersion", caps.gallerydlVersion)
        }
    }

    @Command
    fun getRuntimeCapabilities(invoke: Invoke) {
        scope.launch {
            val appCtx = activity.applicationContext
            val caps = ProcessRunner.capabilities(appCtx)
            lastRuntimeCaps = caps
            invoke.resolve(buildCapabilitiesJson(appCtx, caps))
        }
    }

    private fun resolveToolUpdate(
        invoke: Invoke,
        appCtx: Context,
        res: UpdateYtdlpResult,
    ) {
        val caps = ProcessRunner.capabilities(appCtx)
        lastRuntimeCaps = caps
        eventChannel?.let { ch ->
            ch.send(buildCapabilitiesJson(appCtx, caps, typeTag = "runtimeInitialized"))
        }
        val ret = JSObject().apply {
            put("status", res.status)
            put("updated", res.updated)
            if (res.version != null) put("version", res.version)
            if (res.error != null) put("error", res.error)
        }
        invoke.resolve(ret)
    }

    @Command
    fun updateYtdlp(invoke: Invoke) {
        val args = invoke.parseArgs(UpdateYtdlpArgs::class.java)
        scope.launch {
            val appCtx = activity.applicationContext
            resolveToolUpdate(invoke, appCtx, ProcessRunner.updateYtdlp(appCtx, args.channel))
        }
    }

    @Command
    fun updateGalleryDl(invoke: Invoke) {
        scope.launch {
            val appCtx = activity.applicationContext
            resolveToolUpdate(invoke, appCtx, PythonGalleryRunner.installOrUpdate(appCtx))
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
            preventSleep = args.preventSleep,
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
                platform = args.platform,
                destinationUri = args.destinationUri,
                organizeByPlatform = args.organizeByPlatform,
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
        val activityClass = if (args.incognito) {
            AuthWebViewIncognitoActivity::class.java
        } else {
            AuthWebViewActivity::class.java
        }
        val intent = Intent(activity, activityClass).apply {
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

    @Command
    fun installApk(invoke: Invoke) {
        val args = invoke.parseArgs(InstallApkArgs::class.java)
        val appCtx = activity.applicationContext
        if (isPlayStoreInstall(appCtx)) {
            invoke.reject("In-app APK updates are disabled for Google Play installs.")
            return
        }

        val rawPath = args.apkPath.trim()
        if (rawPath.isEmpty()) {
            invoke.reject("Missing APK path")
            return
        }

        val apkFile = try {
            File(rawPath).canonicalFile
        } catch (e: Throwable) {
            invoke.reject("Invalid APK path: ${e.message}")
            return
        }
        val cacheRoot = appCtx.cacheDir.canonicalFile
        if (
            !apkFile.path.startsWith(cacheRoot.path + File.separator) ||
            !apkFile.isFile ||
            !apkFile.name.endsWith(".apk", ignoreCase = true)
        ) {
            invoke.reject("APK path must point to a valid cached .apk file")
            return
        }

        if (
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
            !appCtx.packageManager.canRequestPackageInstalls()
        ) {
            try {
                val settingsIntent = Intent(
                    Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                    Uri.parse("package:${appCtx.packageName}"),
                ).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                activity.startActivity(settingsIntent)
                invoke.resolve(
                    JSObject().apply {
                        put("launched", false)
                        put("needsInstallPermission", true)
                    },
                )
            } catch (e: Throwable) {
                invoke.reject("Failed to open unknown app install settings: ${e.message}")
            }
            return
        }

        try {
            val apkUri = FileProvider.getUriForFile(
                appCtx,
                "${appCtx.packageName}.fileprovider",
                apkFile,
            )
            val installIntent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(apkUri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            activity.startActivity(installIntent)
            invoke.resolve(
                JSObject().apply {
                    put("launched", true)
                    put("needsInstallPermission", false)
                },
            )
        } catch (e: Throwable) {
            invoke.reject("Failed to launch APK installer: ${e.message}")
        }
    }

    private fun isPlayStoreInstall(context: Context): Boolean {
        return try {
            val pm = context.packageManager
            val installer = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                pm.getInstallSourceInfo(context.packageName).installingPackageName
            } else {
                @Suppress("DEPRECATION")
                pm.getInstallerPackageName(context.packageName)
            }
            installer == "com.android.vending"
        } catch (_: Throwable) {
            false
        }
    }

    private fun captureShareIntent(intent: Intent?, consumeExtra: Boolean) {
        val extracted = ShareIntentBridge.extractUrls(intent)
        if (intent == null) return
        val mode = intent.getStringExtra(ShareIntentBridge.EXTRA_SHARE_MODE)
            ?.takeIf { it == ShareIntentBridge.MODE_PREFILL || it == ShareIntentBridge.MODE_QUICK }
            ?: ShareIntentBridge.MODE_QUICK

        if (consumeExtra) {
            intent.removeExtra(Intent.EXTRA_TEXT)
            intent.removeExtra(ShareIntentBridge.EXTRA_SHARE_MODE)
            val action = intent.action
            if (action == Intent.ACTION_SEND || action == Intent.ACTION_SEND_MULTIPLE) {
                intent.action = null
            }
        }
        if (extracted.isEmpty()) return

        val ch = eventChannel
        for (url in extracted) {
            if (ch != null) {
                ch.send(
                    JSObject().apply {
                        put("type", "share")
                        put("url", url)
                        put("mode", mode)
                    },
                )
            } else {
                pendingShares.add(SharedUrlPayload(url = url, mode = mode))
            }
        }
    }
}
