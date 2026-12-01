package com.openselena.libreget

import android.os.Bundle
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import com.openselena.libreget.androidbridge.AndroidViewportBridge
import kotlin.math.max

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)

    val density = resources.displayMetrics.density.coerceAtLeast(1f)
    ViewCompat.setOnApplyWindowInsetsListener(window.decorView) { view, insets ->
      val systemBars = insets.getInsets(
        WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout(),
      )
      val ime = insets.getInsets(WindowInsetsCompat.Type.ime())
      val topDp = systemBars.top / density
      val bottomDp = systemBars.bottom / density
      val imeDp = max(0, ime.bottom - systemBars.bottom) / density
      AndroidViewportBridge.updateInsets(topDp, bottomDp, imeDp)
      ViewCompat.onApplyWindowInsets(view, insets)
    }

    onBackPressedDispatcher.addCallback(
      this,
      object : OnBackPressedCallback(true) {
        override fun handleOnBackPressed() {
          AndroidViewportBridge.dispatchBackToWebView {
            runOnUiThread {
              moveTaskToBack(true)
            }
          }
        }
      },
    )
  }
}
