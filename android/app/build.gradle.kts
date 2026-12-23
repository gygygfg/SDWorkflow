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
val androidAbis = requestedAbis.ifEmpty {
    // 交付包只带主流 arm64；调试构建保留模拟器与旧机 ABI。
    if (debugBuild) {
        listOf("arm64-v8a", "armeabi-v7a", "x86_64")
    } else {
        listOf("arm64-v8a")
    }
}

android {
    namespace = "com.sdworkflow.app"
    compileSdk = 34
    // zipalign -P 16 从 Build-Tools 35 开始提供；旧工具链无法生成 16 KB 页对齐 APK。
    buildToolsVersion = "35.0.0"

    defaultConfig {
        applicationId = "com.sdworkflow.app"
        minSdk = 24
        targetSdk = 34
        versionCode = 2
        versionName = "2.0.0-alpha.1"
        buildConfigField("String", "P2P_COORD", "\"$escapedP2pCoord\"")
        ndk {
            abiFilters += androidAbis
        }
    }

    buildFeatures {
        buildConfig = true
    }

    packaging {
        jniLibs {
            // 未压缩 .so 才能由 zipalign 按 16 KB 页边界对齐；Android 直接 mmap 加载。
            useLegacyPackaging = false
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
    testImplementation("junit:junit:4.13.2")
}
