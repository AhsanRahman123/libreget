-keepattributes *Annotation*,Signature,InnerClasses,EnclosingMethod
-keep class com.openselena.libreget.androidbridge.** { *; }
-keep class com.yausername.** { *; }
-keep class io.github.junkfood02.** { *; }
-keep class org.apache.commons.compress.** { *; }
-keep class org.tukaani.xz.** { *; }
-dontwarn org.apache.commons.compress.**
-dontwarn org.tukaani.xz.**
-keepclasseswithmembernames class * {
    native <methods>;
}
-keep @app.tauri.annotation.TauriPlugin class * { *; }
-keep @app.tauri.annotation.InvokeArg class * { *; }
-keepclassmembers class * {
    @app.tauri.annotation.Command <methods>;
    @app.tauri.annotation.ActivityCallback <methods>;
    @app.tauri.annotation.PermissionCallback <methods>;
    @android.webkit.JavascriptInterface <methods>;
}
# AGP 9 R8 full mode strips reflective zero-arg Room constructors unless explicitly kept.
-keep class * extends androidx.room.RoomDatabase {
    <init>();
}
-keep class androidx.work.impl.WorkDatabase_Impl {
    <init>();
}
