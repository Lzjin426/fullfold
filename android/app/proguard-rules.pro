# Spike release：R8 开启后的最小保留规则。
# UniFFI 生成的 Kotlin 通过 JNA direct mapping 绑定接口，R8 不能重命名或裁剪。
-keep class uniffi.** { *; }
-keep interface uniffi.** { *; }
-keep class com.sun.jna.** { *; }
-keep interface com.sun.jna.** { *; }
-keep class * implements com.sun.jna.Library { *; }
-dontwarn java.awt.**
-dontwarn javax.swing.**
