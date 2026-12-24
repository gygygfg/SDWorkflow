import java.io.File
import java.util.Properties

import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// 敏感配置只从仓库根目录 .env / 环境变量读取，不进仓库。
val sdwEnv: Map<String, String> = run {
    val out = mutableMapOf<String, String>()
    val file = rootProject.file("../.env")
    if (file.isFile) {
        file.readLines().forEach { raw ->
            val line = raw.trim()
            if (line.isEmpty() || line.startsWith("#")) return@forEach
            val idx = line.indexOf('=')
            if (idx > 0) out[line.substring(0, idx).trim()] = line.substring(idx + 1).trim().trim('"').trim('\'')
        }
    }
    out
}
fun envOrDefault(key: String): String = System.getenv(key) ?: sdwEnv[key] ?: ""
val p2pCoord = envOrDefault("SDW_P2P_COORD")
val escapedP2pCoord = p2pCoord.replace("\\", "\\\\").replace("\"", "\\\"")
val requestedAbis = envOrDefault("SDW_ANDROID_ABIS")
    .split(',', ';')
    .map(String::trim)
    .filter(String::isNotEmpty)
val debugBuild = findProperty("sdwAndroidDebug")?.toString() == "1"
val cargoVersionName = rootProject.file("../Cargo.toml")
    .readLines()
    .firstOrNull { it.trimStart().startsWith("version") && '=' in it }
    ?.substringAfter('"')
    ?.substringBefore('"')
    ?.takeIf { it.isNotBlank() }
    ?: "2.0.0-alpha.1"
val androidVersionName = System.getenv("SDW_VERSION")
    ?.trim()
    .orEmpty()
    .ifBlank { cargoVersionName }
require(androidVersionName == cargoVersionName || androidVersionName.startsWith("$cargoVersionName+")) {
    "Android 版本必须复用工作区版本 $cargoVersionName，当前为 $androidVersionName"
}
val androidAbis = requestedAbis.ifEmpty {
    // 交付包只带主流 arm64；调试构建保留模拟器与旧机 ABI。
    if (debugBuild) {
        listOf("arm64-v8a", "armeabi-v7a", "x86_64")
    } else {
        listOf("arm64-v8a")
    }
}
val configuredNdkPath = listOf(
    System.getenv("ANDROID_NDK_LATEST_HOME"),
    System.getenv("ANDROID_NDK_HOME"),
).firstOrNull { path ->
    !path.isNullOrBlank() && File(path, "source.properties").isFile
}
val configuredNdkVersion = configuredNdkPath
    ?.let { File(it, "source.properties") }
    ?.readLines()
    ?.firstOrNull { line -> line.trim().startsWith("Pkg.Revision") }
    ?.substringAfter('=')
    ?.trim()
    ?.takeIf { version -> version.isNotEmpty() }

android {
    namespace = "com.sdworkflow.app"
    compileSdk = 34
    // zipalign -P 16 从 Build-Tools 35 开始提供；旧工具链无法生成 16 KB 页对齐 APK。
    buildToolsVersion = "35.0.0"
    if (configuredNdkPath != null && configuredNdkVersion != null) {
        ndkPath = configuredNdkPath
        ndkVersion = configuredNdkVersion
    }

    defaultConfig {
        applicationId = "com.sdworkflow.app"
        // Rune 的 Android 宿主与 MediaCodec/MediaPlayer 路径以 API 26 为最低版本。
        minSdk = 26
        targetSdk = 34
        versionCode = 2
        versionName = androidVersionName
        buildConfigField("String", "P2P_COORD", "\"$escapedP2pCoord\"")
        ndk {
            abiFilters += androidAbis
        }
    }

    buildFeatures {
        buildConfig = true
    }

    sourceSets {
        getByName("main") {
            // 直接编译 Rune 官方 RuneView / 输入法 / MediaCodec 宿主，不复制第三方源码。
            java.srcDir(rootProject.file("../third_party/rune/crates/rune/android/src/main/java"))
            // libsdw_android.so 由 scripts/android/build-apk.sh 交叉编译到 target/，不进源码树。
            jniLibs.srcDir(rootProject.file("../target/android/jniLibs"))
        }
    }

    packaging {
        jniLibs {
            // APK 内压缩 .so，安装时由系统解压；ELF 段已在 NDK 编译时按 16 KB 对齐。
            useLegacyPackaging = true
            // Rune 原生库已在 build-apk.sh 中由 NDK llvm-strip 处理，避免 AGP 二次 strip 告警。
            keepDebugSymbols += "**/libsdw_android.so"
            // JNA 已自带精简库，AGP 的符号裁剪会对其产生假告警；仅相差约 13 KB。
            keepDebugSymbols += "**/libjnidispatch.so"
        }
        resources {
            // computer.iroh 的通用 JAR 同时带桌面宿主库；Android 包只保留 lib/<android-abi>/。
            excludes += listOf(
                "darwin-aarch64/**",
                "linux-aarch64/**",
                "linux-x86-64/**",
                "win32-x86-64/**",
            )
        }
    }

    signingConfigs {
        // 正式签名由 scripts/android/build-apk.sh 自动生成并写入 keystore.properties；
        // 手工构建时也可以按 keystore.properties.example 自行配置。
        val propsFile = rootProject.file("keystore.properties")
        if (propsFile.isFile) {
            val props = Properties().apply { propsFile.inputStream().use { load(it) } }
            create("release") {
                storeFile = file(props.getProperty("storeFile"))
                storePassword = props.getProperty("storePassword")
                keyAlias = props.getProperty("keyAlias")
                keyPassword = props.getProperty("keyPassword")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            isDebuggable = false
            isJniDebuggable = false
            signingConfig = signingConfigs.findByName("release")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    lint {
        abortOnError = false
        checkReleaseBuilds = false
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}

dependencies {
    // 公网 P2P：iroh QUIC（直连打洞 + 自建 relay），AAR 里带各 ABI 的 .so。
    implementation("computer.iroh:iroh-android:1.2.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    // 本地二维码扫描，不依赖 Google Play 服务。
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    implementation("androidx.activity:activity-ktx:1.9.2")
    // FileProvider 用于把已校验的缓存 APK 以只读 URI 交给系统安装器。
    implementation("androidx.core:core-ktx:1.13.1")
    testImplementation("junit:junit:4.13.2")
}
