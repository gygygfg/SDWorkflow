package com.sdworkflow.app

import android.content.Context
import android.util.Base64
import android.util.Log
import computer.iroh.Endpoint
import computer.iroh.EndpointAddr
import computer.iroh.EndpointId
import computer.iroh.EndpointOptions
import computer.iroh.RelayMode
import computer.iroh.SecretKey
import computer.iroh.presetMinimal
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeout
import org.json.JSONObject
import java.io.IOException
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URL
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 公网 P2P：把手机 Rune 客户端的本地 TCP 连接接到 iroh QUIC 流上。
 *
 * 手机先向协调服务（`/sdw-coord/lookup?code=...`）用配对码换 ticket，然后
 * 直接拨号：能打洞就直连，打不通自动走跳板机上的 iroh relay。连不上就由
 * 调用方退回公网中转地址（frp）。外层 QUIC 已经端到端加密，不再套 TLS；
 * 权限仍然由设备 token（Cookie）决定。
 */
object P2pTunnel {
    const val ALPN = "sdw/tcp/1"
    private const val TAG = "SDWorkflow"
    private const val PREF_KEY = "p2p_secret"

    /** 手机的 iroh 身份：64 位十六进制私钥，存在 App 私有 SharedPreferences。 */
    private fun secretKey(ctx: Context): ByteArray {
        val prefs = ctx.getSharedPreferences("sdw", Context.MODE_PRIVATE)
        prefs.getString(PREF_KEY, null)?.let { text ->
            val raw = runCatching { hex(text) }.getOrNull()
            if (raw != null && raw.size == 32) return raw
        }
        val secret = SecretKey.generate()
        val bytes = secret.toBytes()
        prefs.edit().putString(PREF_KEY, bytes.joinToString("") { "%02x".format(it) }).apply()
        return bytes
    }

    private fun hex(text: String): ByteArray =
        ByteArray(text.length / 2) { i ->
            text.substring(i * 2, i * 2 + 2).toInt(16).toByte()
        }

    /** 配对码 → ticket。返回 (ticketJson, publicUrl)。 */
    fun lookup(ctx: Context, code: String, coordUrl: String? = null): Pair<String, String> {
        val base = (coordUrl ?: ctx.getSharedPreferences("sdw", Context.MODE_PRIVATE)
            .getString("coord_url", null) ?: BuildConfig.P2P_COORD).trimEnd('/')
        if (base.isBlank()) {
            throw IOException("未配置 P2P 协调服务地址：构建时在 .env 设置 SDW_P2P_COORD")
        }
        val url = URL("$base/lookup?code=${java.net.URLEncoder.encode(code, "UTF-8")}")
        val conn = (url.openConnection() as HttpURLConnection).apply {
            connectTimeout = 8000
            readTimeout = 8000
            requestMethod = "GET"
        }
        try {
            val status = conn.responseCode
            val body = (if (status in 200..299) conn.inputStream else conn.errorStream)
                ?.bufferedReader()?.use { it.readText() } ?: ""
            if (status !in 200..299) {
                throw IOException("协调服务返回 HTTP $status")
            }
            val json = JSONObject(body)
            val ticket = json.getJSONObject("ticket").toString()
            val publicUrl = json.optString("public_url", "")
            return Pair(ticket, publicUrl)
        } finally {
            conn.disconnect()
        }
    }

    class Session(
        private val endpoint: Endpoint,
        private var connection: computer.iroh.Connection,
        val endpointId: String,
        private val addr: EndpointAddr,
    ) {
        private val lock = Mutex()

        /** 连接空闲会被 QUIC 回收；用的时候发现断了就重拨（同一条 ticket）。 */
        private suspend fun liveConnection(): computer.iroh.Connection = lock.withLock {
            if (connection.closeReason() != null) {
                Log.i(TAG, "p2p_reconnect reason=${connection.closeReason()}")
                connection = endpoint.connect(addr, ALPN.toByteArray())
            }
            connection
        }
        private val stopped = AtomicBoolean(false)
        private var server: ServerSocket? = null

        /** 在 127.0.0.1:preferredPort 上开本地 TCP 转发；每个连接开一条 iroh bi-stream。 */
        fun startBridge(
            scope: kotlinx.coroutines.CoroutineScope,
            preferredPort: Int,
            onError: (String) -> Unit,
        ): Int {
            val socket = ServerSocket()
            socket.reuseAddress = true
            socket.bind(InetSocketAddress(InetAddress.getByName("127.0.0.1"), preferredPort))
            server = socket
            scope.launch(Dispatchers.IO) {
                while (!stopped.get()) {
                    val client = try {
                        socket.accept()
                    } catch (e: IOException) {
                        break
                    }
                    launch(Dispatchers.IO) { handle(client, onError) }
                }
            }
            return socket.localPort
        }

        private suspend fun openStream(): computer.iroh.BiStream {
            val first = liveConnection()
            return try {
                first.openBi()
            } catch (e: Exception) {
                lock.withLock {
                    Log.i(TAG, "p2p_stream_retry ${e.message}")
                    connection = endpoint.connect(addr, ALPN.toByteArray())
                    connection.openBi()
                }
            }
        }

        private suspend fun handle(client: Socket, onError: (String) -> Unit) = coroutineScope {
            val bi = try {
                openStream()
            } catch (e: Exception) {
                onError(e.message ?: "openBi 失败")
                client.close()
                return@coroutineScope
            }
            val send = bi.send()
            val recv = bi.recv()
            val up = launch(Dispatchers.IO) {
                try {
                    val input = client.getInputStream()
                    val buf = ByteArray(32 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n < 0) break
                        if (n > 0) send.writeAll(buf.copyOf(n))
                    }
                } catch (_: IOException) {
                } finally {
                    runCatching { send.finish() }
                }
            }
            val down = launch(Dispatchers.IO) {
                try {
                    while (true) {
                        val chunk = recv.read(32u * 1024u) ?: break
                        if (chunk.isEmpty()) break
                        client.getOutputStream().write(chunk)
                        client.getOutputStream().flush()
                    }
                } catch (_: Exception) {
                } finally {
                    runCatching { client.close() }
                }
            }
            joinAll(up, down)
        }

        /** 20 秒一次健康检查：既保活 QUIC，又能发现被回收后会重拨。 */
        fun startHeartbeat(scope: kotlinx.coroutines.CoroutineScope) {
            scope.launch(Dispatchers.IO) {
                while (!stopped.get()) {
                    kotlinx.coroutines.delay(20_000)
                    if (stopped.get()) break
                    try {
                        val bi = openStream()
                        bi.send().writeAll(
                            "GET /api/v1/health HTTP/1.1\r\nHost: p2p\r\nConnection: close\r\n\r\n"
                                .toByteArray(),
                        )
                        bi.send().finish()
                        bi.recv().readToEnd(4096u)
                    } catch (e: Exception) {
                        Log.i(TAG, "p2p_heartbeat_failed ${e.message}")
                    }
                }
            }
        }

        fun close() {
            stopped.set(true)
            runCatching { server?.close() }
            runCatching { connection.close(0L, "bye".toByteArray()) }
            runCatching { endpoint.close() }
        }
    }

    /**
     * 用 ticket 连电脑；relay 缺省用弹板机自建的那个（ticket 里也带着）。
     * 返回的 Session 需要调用方 startBridge。
     */
    suspend fun connect(
        ctx: Context,
        ticketJson: String,
        timeoutMs: Long = 12_000,
    ): Session {
        val json = JSONObject(ticketJson)
        val id = EndpointId.fromString(json.getString("id"))
        var relay: String? = null
        val direct = mutableListOf<String>()
        val addrs = json.optJSONArray("addrs") ?: org.json.JSONArray()
        for (i in 0 until addrs.length()) {
            val item = addrs.getJSONObject(i)
            when {
                item.has("Relay") -> relay = item.getString("Relay")
                item.has("Ip") -> direct.add(item.getString("Ip"))
            }
        }
        if (relay == null && direct.isEmpty()) {
            throw IOException("ticket 里没有可用的 relay 或直连地址")
        }
        val relayMode = if (relay != null) {
            RelayMode.customFromUrls(listOf(relay))
        } else {
            RelayMode.disabled()
        }
        val options = EndpointOptions(
            preset = presetMinimal(),
            secretKey = secretKey(ctx),
            alpns = listOf(ALPN.toByteArray()),
            relayMode = relayMode,
        )
        val endpoint = Endpoint.bind(options)
        val addr = EndpointAddr(id, relay, direct)
        val connection = try {
            withTimeout(timeoutMs) { endpoint.connect(addr, ALPN.toByteArray()) }
        } catch (error: Exception) {
            runCatching { endpoint.close() }
            throw error
        }
        Log.i(TAG, "p2p_connected id=${id.fmtShort()} relay=${relay ?: "disabled"}")
        return Session(endpoint, connection, id.toString(), addr)
    }
}
