package com.openselena.libreget

import android.content.Intent
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.activity.enableEdgeToEdge
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import com.google.android.material.button.MaterialButton
import com.google.android.material.color.DynamicColors
import com.google.android.material.color.MaterialColors
import com.openselena.libreget.androidbridge.ShareIntentBridge

class ShareActivity : AppCompatActivity() {

    private var extractedUrls: List<String> = emptyList()

    override fun onCreate(savedInstanceState: Bundle?) {
        DynamicColors.applyToActivityIfAvailable(this)
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)

        extractedUrls = ShareIntentBridge.extractUrls(intent)
        if (extractedUrls.isEmpty()) {
            Toast.makeText(this, "No downloadable link found", Toast.LENGTH_SHORT).show()
            finish()
            return
        }

        val launchedViaQuickAlias =
            intent?.component?.className?.endsWith("QuickDownloadAlias") == true
        if (launchedViaQuickAlias) {
            dispatchAndFinish(ShareIntentBridge.MODE_QUICK)
            return
        }

        buildBottomSheetUi()
    }

    private fun buildBottomSheetUi() {
        val surfaceColor = MaterialColors.getColor(
            this,
            com.google.android.material.R.attr.colorSurfaceContainerHigh,
            Color.parseColor("#1C1C1E"),
        )
        val onSurface = MaterialColors.getColor(
            this,
            com.google.android.material.R.attr.colorOnSurface,
            Color.WHITE,
        )
        val onSurfaceVariant = MaterialColors.getColor(
            this,
            com.google.android.material.R.attr.colorOnSurfaceVariant,
            Color.parseColor("#B0B0B8"),
        )
        val handleColor = MaterialColors.getColor(
            this,
            com.google.android.material.R.attr.colorOutlineVariant,
            Color.parseColor("#55555E"),
        )

        val root = FrameLayout(this).apply {
            setBackgroundColor(Color.argb(115, 0, 0, 0))
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
            setOnClickListener { finish() }
        }

        val radiusPx = dp(24).toFloat()
        val sheetBg = GradientDrawable().apply {
            setColor(surfaceColor)
            cornerRadii = floatArrayOf(
                radiusPx, radiusPx,
                radiusPx, radiusPx,
                0f, 0f,
                0f, 0f,
            )
        }

        val sheet = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = sheetBg
            setPadding(dp(20), dp(12), dp(20), dp(20))
            isClickable = true
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM,
            )
        }

        val handle = View(this).apply {
            background = GradientDrawable().apply {
                setColor(handleColor)
                cornerRadius = dp(4).toFloat()
            }
            layoutParams = LinearLayout.LayoutParams(dp(36), dp(4)).apply {
                gravity = Gravity.CENTER_HORIZONTAL
                bottomMargin = dp(16)
            }
        }

        val titleView = TextView(this).apply {
            text = if (extractedUrls.size == 1) {
                "Share to LibreGet"
            } else {
                "Share ${extractedUrls.size} links to LibreGet"
            }
            setTextColor(onSurface)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            setTypeface(typeface, android.graphics.Typeface.BOLD)
        }

        val previewView = TextView(this).apply {
            text = extractedUrls.first()
            setTextColor(onSurfaceVariant)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply {
                topMargin = dp(6)
                bottomMargin = dp(18)
            }
        }

        val actionsRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            )
        }

        val openBtn = MaterialButton(
            this,
            null,
            com.google.android.material.R.attr.materialButtonOutlinedStyle,
        ).apply {
            text = "Open in LibreGet"
            minHeight = dp(48)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginEnd = dp(8)
            }
            setOnClickListener { dispatchAndFinish(ShareIntentBridge.MODE_PREFILL) }
        }

        val quickBtn = MaterialButton(this).apply {
            text = "Download"
            minHeight = dp(48)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                marginStart = dp(8)
            }
            setOnClickListener { dispatchAndFinish(ShareIntentBridge.MODE_QUICK) }
        }

        actionsRow.addView(openBtn)
        actionsRow.addView(quickBtn)

        sheet.addView(handle)
        sheet.addView(titleView)
        sheet.addView(previewView)
        sheet.addView(actionsRow)

        ViewCompat.setOnApplyWindowInsetsListener(sheet) { view, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars())
            view.setPadding(dp(20), dp(12), dp(20), dp(20) + bars.bottom)
            insets
        }

        root.addView(sheet)
        setContentView(root)
    }

    private fun dispatchAndFinish(mode: String) {
        if (mode == ShareIntentBridge.MODE_QUICK && ShareIntentBridge.tryDispatchImmediate(extractedUrls, mode)) {
            val label = if (extractedUrls.size == 1) {
                "Queued in LibreGet"
            } else {
                "Queued ${extractedUrls.size} items in LibreGet"
            }
            Toast.makeText(this, label, Toast.LENGTH_SHORT).show()
            finish()
            return
        }

        val forward = Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            putExtra(ShareIntentBridge.EXTRA_SHARE_MODE, mode)
            type = "text/plain"
            if (extractedUrls.size == 1) {
                action = Intent.ACTION_SEND
                putExtra(Intent.EXTRA_TEXT, extractedUrls.first())
            } else {
                action = Intent.ACTION_SEND_MULTIPLE
                putCharSequenceArrayListExtra(Intent.EXTRA_TEXT, ArrayList<CharSequence>(extractedUrls))
            }
        }
        startActivity(forward)
        finish()
    }

    private fun dp(value: Int): Int =
        TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_DIP,
            value.toFloat(),
            resources.displayMetrics,
        ).toInt()
}
