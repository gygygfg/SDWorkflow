package com.sdworkflow.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PairingQrParserTest {
    @Test
    fun parsesDesktopPairingPayload() {
        val parsed = PairingQrParser.parse(
            "https://192.168.1.8:8443/pair?code=123456&fp=abc",
        )
        assertEquals("123456", parsed?.code)
        assertEquals("https://192.168.1.8:8443", parsed?.serverUrl)
    }

    @Test
    fun acceptsRawSixDigitCodeAndRejectsInvalidPayload() {
        val parsed = PairingQrParser.parse("654321")
        assertEquals("654321", parsed?.code)
        assertNull(parsed?.serverUrl)
        assertNull(PairingQrParser.parse("https://192.168.1.8:8443/pair?fp=abc"))
        assertNull(PairingQrParser.parse("not-a-pairing-code"))
    }
}
