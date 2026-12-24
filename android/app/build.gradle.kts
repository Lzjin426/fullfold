plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "com.lzjin.fullfold.spike"
    compileSdk = 37
    compileSdkMinor = 2
    buildToolsVersion = "37.0.0"

    defaultConfig {
        applicationId = "com.lzjin.fullfold.spike"
        minSdk = 29
        targetSdk = 37
        versionCode = 1
        versionName = "0.0.1-ffi-spike"
        // 指定 NDK 29（已装），让 AGP 用 NDK llvm-strip 剥离 jniLibs 符号。
        ndkVersion = "29.0.14206865"
        // Spike 只保留 x86_64（Windows AVD）与 arm64-v8a（真机/arm64 体积对比）。
        ndk {
            abiFilters += listOf("x86_64", "arm64-v8a")
        }
    }

    buildTypes {
        release {
            // 体积对比：R8 压缩 + 资源压缩；spike 用 debug 签名便于模拟器安装实测。
            isMinifyEnabled = true
            isShrinkResources = true
            signingConfig = signingConfigs.getByName("debug")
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
            // UniFFI/JNA 直接 dlopen APK 内未压缩 .so。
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
    // UniFFI 0.33 生成的 Kotlin 绑定运行在 JNA 之上（AAR 自带各 ABI 的 libjnidispatch.so）。
    implementation(libs.jna) { artifact { type = "aar" } }

    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)
}
