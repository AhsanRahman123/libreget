package com.openselena.libreget.androidbridge

import android.content.ContentValues
import android.content.Context
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import java.io.File
import java.util.Locale

data class ExportResult(
    val exportedPath: String?,
    val contentUri: String?,
    val mimeType: String?,
)

object MediaStoreExporter {
    private val VIDEO_EXTS = setOf("mp4", "mkv", "webm", "mov", "avi", "m4v", "ts", "flv")
    private val AUDIO_EXTS = setOf("mp3", "m4a", "flac", "opus", "ogg", "wav", "aac", "wma")
    private val IMAGE_EXTS = setOf("jpg", "jpeg", "png", "webp", "gif", "bmp", "avif")

    fun export(context: Context, sourcePath: String, title: String): ExportResult {
        val source = File(sourcePath)
        if (!source.exists()) {
            return ExportResult(null, null, null)
        }

        if (source.isDirectory) {
            var count = 0
            source.walkTopDown().maxDepth(3).filter { it.isFile && !it.name.startsWith(".") }.forEach { f ->
                if (count < 64) {
                    exportSingleFile(context.applicationContext, f, deleteStagedOnSuccess = false)
                    count++
                }
            }
            return ExportResult(source.absolutePath, null, null)
        }

        return exportSingleFile(context.applicationContext, source, deleteStagedOnSuccess = true)
    }

    private enum class MediaKind { Video, Audio, Image, Download }

    private fun classifyExt(ext: String): MediaKind = when (ext.lowercase(Locale.ROOT)) {
        in VIDEO_EXTS -> MediaKind.Video
        in AUDIO_EXTS -> MediaKind.Audio
        in IMAGE_EXTS -> MediaKind.Image
        else -> MediaKind.Download
    }

    private fun resolveMimeType(file: File, kind: MediaKind): String {
        val ext = file.extension.lowercase(Locale.ROOT)
        val fromMap = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
        if (!fromMap.isNullOrBlank()) return fromMap
        return when (kind) {
            MediaKind.Video -> "video/mp4"
            MediaKind.Audio -> "audio/mpeg"
            MediaKind.Image -> "image/jpeg"
            MediaKind.Download -> "application/octet-stream"
        }
    }

    private fun relativeDirFor(kind: MediaKind): String = when (kind) {
        MediaKind.Video -> "${Environment.DIRECTORY_MOVIES}/LibreGet"
        MediaKind.Audio -> "${Environment.DIRECTORY_MUSIC}/LibreGet"
        MediaKind.Image -> "${Environment.DIRECTORY_PICTURES}/LibreGet"
        MediaKind.Download -> "${Environment.DIRECTORY_DOWNLOADS}/LibreGet"
    }

    private fun exportSingleFile(
        appCtx: Context,
        source: File,
        deleteStagedOnSuccess: Boolean,
    ): ExportResult {
        val kind = classifyExt(source.extension)
        val mime = resolveMimeType(source, kind)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            return exportViaMediaStoreQ(appCtx, source, kind, mime, deleteStagedOnSuccess)
        }

        val publicBase = when (kind) {
            MediaKind.Video -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MOVIES)
            MediaKind.Audio -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MUSIC)
            MediaKind.Image -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_PICTURES)
            MediaKind.Download -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        }
        return try {
            val destDir = File(publicBase, "LibreGet")
            if (!destDir.exists()) destDir.mkdirs()
            val destFile = uniqueTargetFile(destDir, source.name)
            source.inputStream().use { input ->
                destFile.outputStream().use { output ->
                    input.copyTo(output, 65536)
                }
            }
            MediaScannerConnection.scanFile(appCtx, arrayOf(destFile.absolutePath), arrayOf(mime), null)
            if (deleteStagedOnSuccess && destFile.length() == source.length()) {
                source.delete()
            }
            ExportResult(destFile.absolutePath, Uri.fromFile(destFile).toString(), mime)
        } catch (_: Throwable) {
            ExportResult(source.absolutePath, null, mime)
        }
    }

    @androidx.annotation.RequiresApi(Build.VERSION_CODES.Q)
    private fun exportViaMediaStoreQ(
        appCtx: Context,
        source: File,
        kind: MediaKind,
        mime: String,
        deleteStagedOnSuccess: Boolean,
    ): ExportResult {
        val resolver = appCtx.contentResolver
        val collection: Uri = when (kind) {
            MediaKind.Video -> MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
            MediaKind.Audio -> MediaStore.Audio.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
            MediaKind.Image -> MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
            MediaKind.Download -> MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        }

        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, source.name)
            put(MediaStore.MediaColumns.MIME_TYPE, mime)
            put(MediaStore.MediaColumns.RELATIVE_PATH, relativeDirFor(kind))
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }

        val itemUri = resolver.insert(collection, values)
            ?: return ExportResult(source.absolutePath, null, mime)

        try {
            resolver.openOutputStream(itemUri)?.use { output ->
                source.inputStream().use { input ->
                    input.copyTo(output, 65536)
                }
            } ?: run {
                resolver.delete(itemUri, null, null)
                return ExportResult(source.absolutePath, null, mime)
            }

            val published = ContentValues().apply {
                put(MediaStore.MediaColumns.IS_PENDING, 0)
            }
            resolver.update(itemUri, published, null, null)

            val resolvedPath = queryDataPath(resolver, itemUri)
            val usablePublicPath = resolvedPath?.let { File(it) }
                ?.takeIf { it.exists() && it.canRead() && it.length() == source.length() }
                ?.absolutePath

            if (deleteStagedOnSuccess && usablePublicPath != null && usablePublicPath != source.absolutePath) {
                source.delete()
            }

            return ExportResult(
                exportedPath = usablePublicPath ?: source.absolutePath,
                contentUri = itemUri.toString(),
                mimeType = mime,
            )
        } catch (_: Throwable) {
            try {
                resolver.delete(itemUri, null, null)
            } catch (_: Throwable) {
            }
            return ExportResult(source.absolutePath, null, mime)
        }
    }

    private fun queryDataPath(resolver: android.content.ContentResolver, uri: Uri): String? {
        return try {
            resolver.query(uri, arrayOf(MediaStore.MediaColumns.DATA), null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val idx = cursor.getColumnIndex(MediaStore.MediaColumns.DATA)
                    if (idx >= 0) cursor.getString(idx) else null
                } else {
                    null
                }
            }
        } catch (_: Throwable) {
            null
        }
    }

    private fun uniqueTargetFile(dir: File, name: String): File {
        var candidate = File(dir, name)
        if (!candidate.exists()) return candidate
        val base = candidate.nameWithoutExtension
        val ext = candidate.extension
        var counter = 1
        while (candidate.exists()) {
            val fileName = if (ext.isEmpty()) "$base ($counter)" else "$base ($counter).$ext"
            candidate = File(dir, fileName)
            counter++
        }
        return candidate
    }
}
