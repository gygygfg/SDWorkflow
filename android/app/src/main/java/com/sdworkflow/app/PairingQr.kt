package com.sdworkflow.app

import java.net.URI
import java.net.URLDecoder

data class PairingQr(
    val code: String,
    val serverUrl: String?,
)

object PairingQrParser {
    private val rawCode = Regex("^\\d{6}$")
    private val pairingCode = Regex("^[A-Za-z0-9]{4,16}$")

    fun parse(raw: String): PairingQr? {
        val text = raw.trim()
        if (rawCode.matches(text)) return PairingQr(text, null)

        val uri = runCatching { URI(text) }.getOrNull() ?: return null
        val code = parseQuery(uri.rawQuery)["code"]
            ?.trim()
            ?.takeIf(pairingCode::matches)
            ?: return null
        val scheme = uri.scheme?.lowercase()
        val host = uri.host?.takeIf(String::isNotBlank)
        val serverUrl = if (
            (scheme == "http" || scheme == "https") && host != null
        ) {
            val authority = if (host.contains(':')) "[$host]" else host
            if (uri.port >= 0) "$scheme://$authority:${uri.port}" else "$scheme://$authority"
        } else {
            null
        }
        return PairingQr(code, serverUrl)
    }

    private fun parseQuery(query: String?): Map<String, String> {
        if (query.isNullOrBlank()) return emptyMap()
        return query.split('&').mapNotNull { part ->
            val index = part.indexOf('=')
            if (index <= 0) return@mapNotNull null
            val key = part.substring(0, index)
            val rawValue = part.substring(index + 1)
            val value = runCatching {
                URLDecoder.decode(rawValue, "UTF-8")
            }.getOrDefault(rawValue)
            key to value
        }.toMap()
    }
}
