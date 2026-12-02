package com.openselena.libreget.androidbridge

import android.content.Intent

data class SharedUrlPayload(
    val url: String,
    val mode: String,
)

object ShareIntentBridge {
    const val EXTRA_SHARE_MODE = "com.openselena.libreget.SHARE_MODE"
    const val MODE_QUICK = "quick"
    const val MODE_PREFILL = "prefill"

    @Volatile
    private var dispatcher: ((List<SharedUrlPayload>) -> Boolean)? = null

    fun registerDispatcher(handler: (List<SharedUrlPayload>) -> Boolean) {
        dispatcher = handler
    }

    fun clearDispatcher() {
        dispatcher = null
    }

    fun extractUrls(intent: Intent?): List<String> {
        if (intent == null) return emptyList()
        val action = intent.action ?: return emptyList()
        if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) {
            return emptyList()
        }

        val extracted = ArrayList<String>()
        if (action == Intent.ACTION_SEND) {
            ProcessCommandUtils.extractUrlFromShareText(intent.getStringExtra(Intent.EXTRA_TEXT))
                ?.let { extracted.add(it) }
        } else {
            val list = intent.getCharSequenceArrayListExtra(Intent.EXTRA_TEXT)
            if (list != null) {
                for (item in list) {
                    ProcessCommandUtils.extractUrlFromShareText(item?.toString())
                        ?.let { extracted.add(it) }
                }
            }
        }
        return extracted.distinct()
    }

    fun tryDispatchImmediate(urls: List<String>, mode: String): Boolean {
        val current = dispatcher ?: return false
        if (urls.isEmpty()) return false
        return current(urls.map { SharedUrlPayload(url = it, mode = mode) })
    }
}
