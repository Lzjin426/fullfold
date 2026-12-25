import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

// 正式 release 签名只从环境变量或仓库外私密 properties 文件读取（均不入库、不打印、不进 BuildConfig）：
//   FULLFOLD_ANDROID_KEYSTORE_PATH / FULLFOLD_ANDROID_STORE_PASSWORD /
//   FULLFOLD_ANDROID_KEY_ALIAS / FULLFOLD_ANDROID_KEY_PASSWORD
// 或 FULLFOLD_ANDROID_KEYSTORE_PROPERTIES=<仓库外 .properties 路径>（键：fullfold.android.keystorePath 等）。
val releaseKeystoreProps: Properties = Properties().apply {
    val path = System.getenv("FULLFOLD_ANDROID_KEYSTORE_PROPERTIES")
    if (!path.isNullOrBlank()) {
        val propsFile = file(path)
        if (propsFile.isFile) propsFile.inputStream().use { load(it) }
    }
}

fun releaseSecret(envName: String, propName: String): String? =
    System.getenv(envName)?.takeIf { it.isNotBlank() }
        ?: releaseKeystoreProps.getProperty(propName)?.takeIf { it.isNotBlank() }

val releaseStoreFilePath: String? = releaseSecret("FULLFOLD_ANDROID_KEYSTORE_PATH", "fullfold.android.keystorePath")
val releaseStorePasswordValue: String? = releaseSecret("FULLFOLD_ANDROID_STORE_PASSWORD", "fullfold.android.storePassword")
val releaseKeyAliasValue: String? = releaseSecret("FULLFOLD_ANDROID_KEY_ALIAS", "fullfold.android.keyAlias")
val releaseKeyPasswordValue: String? = releaseSecret("FULLFOLD_ANDROID_KEY_PASSWORD", "fullfold.android.keyPassword")
val hasReleaseSigning: Boolean = !releaseStoreFilePath.isNullOrBlank() &&
    !releaseStorePasswordValue.isNullOrBlank() &&
    !releaseKeyAliasValue.isNullOrBlank() &&
    !releaseKeyPasswordValue.isNullOrBlank()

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
        versionName = "0.0.1"
    }

    signingConfigs {
        if (hasReleaseSigning) {
            create("release") {
                storeFile = file(releaseStoreFilePath!!)
                storePassword = releaseStorePasswordValue
                keyAlias = releaseKeyAliasValue
                keyPassword = releaseKeyPasswordValue
            }
        }
    }

    buildTypes {
        getByName("debug") {
            // 本地模拟器联调：x86_64（AVD）+ arm64-v8a（真机）。
            ndk {
                abiFilters.clear()
                abiFilters += listOf("x86_64", "arm64-v8a")
            }
        }
        getByName("release") {
            // 正式包仅 arm64-v8a；缺少正式签名时显式警告并临时回退 debug 仅用于本地演练，
            // scripts/android_release_check.py 不带 --allow-debug-sign 会直接 FAIL，不得对外分发。
            if (hasReleaseSigning) {
                signingConfig = signingConfigs.getByName("release")
            } else {
                logger.warn("Fullfold: FULLFOLD_ANDROID_* release signing env/properties not set; release falls back to debug signing for local rehearsal only (do not distribute).")
                signingConfig = signingConfigs.getByName("debug")
            }
            ndk {
                abiFilters.clear()
                abiFilters += listOf("arm64-v8a")
            }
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
    implementation(libs.androidx.lifecycle.runtime.compose)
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
