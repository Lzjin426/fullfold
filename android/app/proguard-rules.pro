# Fullfold Android release R8 rules.
#
# Compose / Material3 / AndroidX ship consumer ProGuard rules in their AARs,
# and the app has no reflection, serialization or JNI surface yet, so no extra
# keep rules are expected. Add only minimal keeps here if R8 strips a required
# class (record the reason alongside each rule).
#
# Release signing is not configured yet; the release build type temporarily
# reuses the debug signingConfig for on-emulator size/startup baseline only.

# UniFFI + JNA (Rust read-only FFI pre-integration).
# - UniFFI generated bindings and JNA direct-mapping interfaces are accessed via JNA reflection;
#   R8 must not rename or strip them.
# - JNA references AWT/Swing types on desktop only; Android needs no warnings.
-keep class uniffi.** { *; }
-keep interface uniffi.** { *; }
-keep class com.sun.jna.** { *; }
-keep interface com.sun.jna.** { *; }
-keep class * implements com.sun.jna.Library { *; }
-dontwarn java.awt.**
-dontwarn javax.swing.**
