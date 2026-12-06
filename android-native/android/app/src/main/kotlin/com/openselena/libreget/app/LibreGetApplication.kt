package com.openselena.libreget.app

import android.app.Application
import android.os.Build
import com.openselena.libreget.app.core.AppReleaseManager
import com.openselena.libreget.app.core.LibreGetRuntime
import com.openselena.libreget.app.ui.parts.Str
import java.io.File

/** 进程一起来就建 Rust 核心（前台服务、分享进来的链接、界面都要用；App 被系统结束后再打开，核心会接着下没下完的） */
class LibreGetApplication : Application() {
  override fun onCreate() {
    super.onCreate()
    Str.res = resources
    Str.ctx = this
    if (isIncognitoProcess()) return
    AppReleaseManager.cleanStaleApks(this)
    LibreGetRuntime.init(this)
  }

  private fun isIncognitoProcess(): Boolean {
    val name = if (Build.VERSION.SDK_INT >= 28) {
      getProcessName()
    } else {
      runCatching { File("/proc/self/cmdline").readText().substringBefore('\u0000') }.getOrNull()
    }
    return name?.endsWith(":incognito_process") == true
  }
}
