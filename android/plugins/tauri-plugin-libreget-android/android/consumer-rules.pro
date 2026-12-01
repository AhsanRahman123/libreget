-keepattributes *Annotation*,Signature,InnerClasses,EnclosingMethod
-keep class com.openselena.libreget.androidbridge.** { *; }
-keep class com.yausername.** { *; }
-keep @app.tauri.annotation.TauriPlugin class * { *; }
-keep @app.tauri.annotation.InvokeArg class * { *; }
-keepclassmembers class * {
    @app.tauri.annotation.Command <methods>;
    @app.tauri.annotation.ActivityCallback <methods>;
    @app.tauri.annotation.PermissionCallback <methods>;
    @android.webkit.JavascriptInterface <methods>;
}
