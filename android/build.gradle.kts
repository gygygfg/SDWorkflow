plugins {
    id("com.android.application") version "8.2.2" apply false
    // 公网 P2P：iroh 的 Kotlin 绑定是 Kotlin 2.2 编译的，消费端必须同代。
    id("org.jetbrains.kotlin.android") version "2.2.21" apply false
}
