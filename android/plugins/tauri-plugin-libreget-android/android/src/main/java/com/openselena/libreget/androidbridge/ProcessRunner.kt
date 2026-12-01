package com.openselena.libreget.androidbridge

import android.content.Context
import android.content.pm.ApplicationInfo
import android.os.Build
import com.yausername.ffmpeg.FFmpeg
import com.yausername.youtubedl_android.YoutubeDL
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.util.concurrent.ConcurrentHashMap
import kotlin.concurrent.thread
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

data class ProcessExecutionResult(
    val success: Boolean,
    val exitCode: Int?,
    val stdout: String,
    val stderr: String,
    val cancelled: Boolean,
)

data class BridgeCapabilities(
    val ytdlpReady: Boolean,
    val ffmpegReady: Boolean,
    val ffprobeReady: Boolean,
    val extractNativeLibs: Boolean,
    val apiLevel: Int,
)

object ProcessRunner {
    private const val MAX_CAPTURED_BYTES = 16 * 1024 * 1024

    private val initLock = Any()
    @Volatile
    private var initialized = false

    private val activeProcesses = ConcurrentHashMap<String, Process>()
    private val cancelledRuns = ConcurrentHashMap.newKeySet<String>()

    fun ensureInitialized(context: Context): Boolean {
        if (initialized) return true
        synchronized(initLock) {
            if (initialized) return true
            val appCtx = context.applicationContext
            return try {
                YoutubeDL.getInstance().init(appCtx)
                FFmpeg.getInstance().init(appCtx)
                initialized = true
                true
            } catch (_: Throwable) {
                false
            }
        }
    }

    private fun nativeBinDir(context: Context): File =
        File(context.applicationContext.applicationInfo.nativeLibraryDir)

    private fun baseDir(context: Context): File =
        File(context.applicationContext.noBackupFilesDir, YoutubeDL.baseName)

    private fun ytdlpBinary(context: Context): File =
        File(File(baseDir(context), YoutubeDL.ytdlpDirName), YoutubeDL.ytdlpBin)

    private fun pythonBinary(context: Context): File =
        File(nativeBinDir(context), "libpython.so")

    private fun ffmpegBinary(context: Context): File =
        File(nativeBinDir(context), "libffmpeg.so")

    private fun ffprobeBinary(context: Context): File =
        File(nativeBinDir(context), "libffprobe.so")

    fun capabilities(context: Context): BridgeCapabilities {
        val ready = ensureInitialized(context)
        val appCtx = context.applicationContext
        val extractNativeLibs =
            (appCtx.applicationInfo.flags and ApplicationInfo.FLAG_EXTRACT_NATIVE_LIBS) != 0
        return BridgeCapabilities(
            ytdlpReady = ready && pythonBinary(appCtx).exists() && ytdlpBinary(appCtx).exists(),
            ffmpegReady = ready && ffmpegBinary(appCtx).exists(),
            ffprobeReady = ready && ffprobeBinary(appCtx).exists(),
            extractNativeLibs = extractNativeLibs,
            apiLevel = Build.VERSION.SDK_INT,
        )
    }

    fun isToolAvailable(context: Context, tool: String): Boolean {
        val caps = capabilities(context)
        return when (tool) {
            "yt-dlp" -> caps.ytdlpReady
            "ffmpeg" -> caps.ffmpegReady
            "ffprobe" -> caps.ffprobeReady
            else -> false
        }
    }

    suspend fun getToolVersion(context: Context, tool: String): String? = withContext(Dispatchers.IO) {
        if (!ensureInitialized(context)) return@withContext null
        val appCtx = context.applicationContext
        if (tool == "yt-dlp") {
            val ver = YoutubeDL.getInstance().versionName(appCtx)
                ?: YoutubeDL.getInstance().version(appCtx)
            if (!ver.isNullOrBlank()) {
                return@withContext ver.trim()
            }
            val res = execute(appCtx, "ver-ytdlp", "yt-dlp", listOf("--version"), null)
            return@withContext if (res.success) {
                res.stdout.lineSequence().firstOrNull()?.trim()?.takeIf { it.isNotEmpty() }
            } else {
                null
            }
        }
        if (tool == "ffmpeg" || tool == "ffprobe") {
            val res = execute(appCtx, "ver-$tool", tool, listOf("-version"), null)
            if (res.success) {
                val firstLine = res.stdout.lineSequence().firstOrNull() ?: return@withContext null
                return@withContext firstLine.trim().split(Regex("\\s+")).getOrNull(2)
            }
        }
        null
    }

    private fun buildCommand(context: Context, tool: String, rawArgs: List<String>): List<String>? {
        val appCtx = context.applicationContext
        return when (tool) {
            "yt-dlp" -> {
                val python = pythonBinary(appCtx)
                val ytdlp = ytdlpBinary(appCtx)
                val ffmpeg = ffmpegBinary(appCtx)
                if (!python.exists() || !ytdlp.exists()) return null

                val cmd = ArrayList<String>(rawArgs.size + 4)
                cmd.add(python.absolutePath)
                cmd.add(ytdlp.absolutePath)

                var hasFfmpegLoc = false
                var i = 0
                while (i < rawArgs.size) {
                    val arg = rawArgs[i]
                    if (arg == "--ffmpeg-location" && i + 1 < rawArgs.size && rawArgs[i + 1] == "ffmpeg") {
                        if (ffmpeg.exists()) {
                            cmd.add(arg)
                            cmd.add(ffmpeg.absolutePath)
                        }
                        hasFfmpegLoc = true
                        i += 2
                        continue
                    }
                    if (arg == "--ffmpeg-location" || arg.startsWith("--ffmpeg-location=")) {
                        hasFfmpegLoc = true
                    }
                    cmd.add(arg)
                    i++
                }

                val isVersionOnly = rawArgs.size <= 1 && rawArgs.firstOrNull() == "--version"
                if (!hasFfmpegLoc && !isVersionOnly && ffmpeg.exists()) {
                    cmd.add(2, "--ffmpeg-location")
                    cmd.add(3, ffmpeg.absolutePath)
                }
                cmd
            }
            "ffmpeg" -> {
                val ffmpeg = ffmpegBinary(appCtx)
                if (!ffmpeg.exists()) return null
                ArrayList<String>(rawArgs.size + 1).apply {
                    add(ffmpeg.absolutePath)
                    addAll(rawArgs)
                }
            }
            "ffprobe" -> {
                val ffprobe = ffprobeBinary(appCtx)
                if (!ffprobe.exists()) return null
                ArrayList<String>(rawArgs.size + 1).apply {
                    add(ffprobe.absolutePath)
                    addAll(rawArgs)
                }
            }
            else -> null
        }
    }

    fun cancel(runId: String): Boolean {
        cancelledRuns.add(runId)
        val process = activeProcesses.remove(runId) ?: return false
        return try {
            process.destroy()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && process.isAlive) {
                process.destroyForcibly()
            }
            true
        } catch (_: Throwable) {
            false
        }
    }

    suspend fun execute(
        context: Context,
        runId: String,
        tool: String,
        args: List<String>,
        onLine: ((stream: String, line: String) -> Unit)?,
    ): ProcessExecutionResult = withContext(Dispatchers.IO) {
        val appCtx = context.applicationContext
        if (!ensureInitialized(appCtx)) {
            return@withContext ProcessExecutionResult(
                success = false,
                exitCode = null,
                stdout = "",
                stderr = "Android yt-dlp/FFmpeg runtime failed to initialize",
                cancelled = false,
            )
        }

        if (cancelledRuns.remove(runId)) {
            return@withContext ProcessExecutionResult(
                success = false,
                exitCode = -1,
                stdout = "",
                stderr = "Cancelled",
                cancelled = true,
            )
        }

        val command = buildCommand(appCtx, tool, args)
            ?: return@withContext ProcessExecutionResult(
                success = false,
                exitCode = null,
                stdout = "",
                stderr = "Tool '$tool' binary is missing in nativeLibraryDir",
                cancelled = false,
            )

        val base = baseDir(appCtx)
        val packages = File(base, "packages")
        val pythonPkg = File(packages, "python")
        val ffmpegPkg = File(packages, "ffmpeg")
        val binDir = nativeBinDir(appCtx)

        val ldPaths = listOfNotNull(
            binDir.absolutePath,
            File(pythonPkg, "usr/lib").absolutePath,
            File(ffmpegPkg, "usr/lib").absolutePath,
            System.getenv("LD_LIBRARY_PATH"),
        ).filter { it.isNotEmpty() }.joinToString(":")

        val builder = ProcessBuilder(command)
        builder.environment().apply {
            this["LD_LIBRARY_PATH"] = ldPaths
            this["SSL_CERT_FILE"] = File(pythonPkg, "usr/etc/tls/cert.pem").absolutePath
            this["PYTHONHOME"] = File(pythonPkg, "usr").absolutePath
            this["HOME"] = File(pythonPkg, "usr").absolutePath
            this["TMPDIR"] = appCtx.cacheDir.absolutePath
            this["PATH"] = listOfNotNull(System.getenv("PATH"), binDir.absolutePath)
                .filter { it.isNotEmpty() }
                .joinToString(":")
        }

        val process = try {
            builder.start()
        } catch (e: Throwable) {
            return@withContext ProcessExecutionResult(
                success = false,
                exitCode = null,
                stdout = "",
                stderr = e.message ?: "Failed to start $tool",
                cancelled = false,
            )
        }

        activeProcesses[runId] = process
        if (cancelledRuns.contains(runId)) {
            cancel(runId)
            cancelledRuns.remove(runId)
            return@withContext ProcessExecutionResult(
                success = false,
                exitCode = -1,
                stdout = "",
                stderr = "Cancelled",
                cancelled = true,
            )
        }

        val stdoutBuf = StringBuilder()
        val stderrBuf = StringBuilder()

        val stdoutThread = thread(start = true, name = "libreget-stdout-$runId") {
            try {
                BufferedReader(InputStreamReader(process.inputStream, Charsets.UTF_8)).use { reader ->
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (stdoutBuf.length + line.length + 1 <= MAX_CAPTURED_BYTES) {
                            stdoutBuf.append(line).append('\n')
                        }
                        onLine?.invoke("stdout", line)
                    }
                }
            } catch (_: Throwable) {
            }
        }

        val stderrThread = thread(start = true, name = "libreget-stderr-$runId") {
            try {
                BufferedReader(InputStreamReader(process.errorStream, Charsets.UTF_8)).use { reader ->
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (stderrBuf.length + line.length + 1 <= MAX_CAPTURED_BYTES) {
                            stderrBuf.append(line).append('\n')
                        }
                        onLine?.invoke("stderr", line)
                    }
                }
            } catch (_: Throwable) {
            }
        }

        val exitCode = try {
            val code = process.waitFor()
            stdoutThread.join(5000)
            stderrThread.join(5000)
            code
        } catch (_: InterruptedException) {
            process.destroy()
            -1
        } finally {
            activeProcesses.remove(runId)
        }

        val wasCancelled = cancelledRuns.remove(runId)
        ProcessExecutionResult(
            success = !wasCancelled && exitCode == 0,
            exitCode = exitCode,
            stdout = stdoutBuf.toString(),
            stderr = stderrBuf.toString(),
            cancelled = wasCancelled,
        )
    }
}
