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

android {
    namespace = "com.sdworkflow.app"
    compileSdk = 34
    buildToolsVersion = "34.0.0"

    defaultConfig {
        applicationId = "com.sdworkflow.app"
        minSdk = 24
        targetSdk = 34
        versionCode = 2
        versionName = "2.0.0-alpha.1"
        buildConfigField("String", "P2P_COORD", "\"$escapedP2pCoord\"")
    }

    buildFeatures {
        buildConfig = true
    }

    signingConfigs {
        // 正式签名：复制 android/keystore.properties.example 为 keystore.properties 再填。
        // 没有该文件时 release 产物保持未签名，debug 仍用 Android 默认 debug key。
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
}
