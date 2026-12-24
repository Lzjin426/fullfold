# Fullfold Android release R8 rules.
#
# Compose / Material3 / AndroidX ship consumer ProGuard rules in their AARs,
# and the app has no reflection, serialization or JNI surface yet, so no extra
# keep rules are expected. Add only minimal keeps here if R8 strips a required
# class (record the reason alongside each rule).
#
# Release signing is not configured yet; the release build type temporarily
# reuses the debug signingConfig for on-emulator size/startup baseline only.
