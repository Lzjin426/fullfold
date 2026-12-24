plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "com.lzjin.fullfold"
    compileSdk = 37
    compileSdkMinor = 2
    buildToolsVersion = "37.0.0"
    // NDK 29 lets AGP strip jniLibs .so with llvm-strip (matches build_rust.sh toolchain).
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "com.lzjin.fullfold"
        minSdk = 29
        targetSdk = 37
        versionCode = 1
        versionName = "0.1.0"
        // Local FFI pre-integration builds x86_64 (emulator) + arm64-v8a (device).
        // Formal release may drop to arm64-only once ABI/size decisions land (see docs/FFI_INTEGRATION.md).
        ndk {
            abiFilters += listOf("x86_64", "arm64-v8a")
        }
    }

    buildTypes {
        release {
            // TODO(M2 size baseline): 正式签名尚未配置，暂复用 debug 签名以便模拟器安装实测；
            // 仅用于体积/冷启动基线测量，正式签名另配（与 FFI spike 一致），不得用于对外分发。
            signingConfig = signingConfigs.getByName("debug")
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
        jniLibs {
            // UniFFI/JNA dlopen .so directly from the APK; keep them uncompressed and page-aligned.
            useLegacyPackaging = false
        }
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.foundation)
    implementation(libs.androidx.compose.material3)
    implementation(libs.kotlinx.coroutines.android)
    // UniFFI 0.33 generated bindings (uniffi.fullfold_android_ffi) run on JNA direct mapping.
    implementation(libs.jna) { artifact { type = "aar" } }
    implementation(libs.icons.lucide) {
        exclude(group = "org.jetbrains.compose.foundation", module = "foundation")
    }

    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)
}
