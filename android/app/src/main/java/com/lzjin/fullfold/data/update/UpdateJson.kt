package com.lzjin.fullfold.data.update

/** 更新清单解析专用的最小严格 JSON 读取器：顶层必须为平铺对象，未知字段安全跳过。 */
internal sealed interface JsonValue {
    data class Str(val value: String) : JsonValue
    data class IntNum(val value: Long) : JsonValue
    data object Other : JsonValue
}

internal fun JsonValue?.stringOrNull(): String? = (this as? JsonValue.Str)?.value

internal fun JsonValue?.intOrNull(): Long? = (this as? JsonValue.IntNum)?.value

internal class JsonFormatException(message: String) : Exception(message)

internal object FlatJsonParser {
    private const val MAX_DEPTH = 16

    fun parseObject(raw: String): Map<String, JsonValue> {
        val reader = Reader(raw)
        reader.skipWhitespace()
        if (reader.peek() != '{') throw JsonFormatException("expected_object")
        reader.advance()
        val result = LinkedHashMap<String, JsonValue>()
        reader.skipWhitespace()
        if (reader.peek() == '}') {
            reader.advance()
            reader.skipWhitespace()
            if (!reader.atEnd()) throw JsonFormatException("trailing")
            return result
        }
        while (true) {
            reader.skipWhitespace()
            if (reader.peek() != '"') throw JsonFormatException("expected_key")
            val key = reader.readString()
            if (result.containsKey(key)) throw JsonFormatException("duplicate_key")
            reader.skipWhitespace()
            if (reader.peek() != ':') throw JsonFormatException("expected_colon")
            reader.advance()
            reader.skipWhitespace()
            val value = when (reader.peek()) {
                '{', '[' -> {
                    reader.skipComposite(1)
                    JsonValue.Other
                }
                else -> reader.readScalar()
            }
            result[key] = value
            reader.skipWhitespace()
            when (reader.peek()) {
                ',' -> reader.advance()
                '}' -> {
                    reader.advance()
                    break
                }
                else -> throw JsonFormatException("expected_separator")
            }
        }
        reader.skipWhitespace()
        if (!reader.atEnd()) throw JsonFormatException("trailing")
        return result
    }

    private class Reader(private val text: String) {
        private var index = 0

        fun atEnd(): Boolean = index >= text.length

        fun peek(): Char = if (index < text.length) text[index] else '\u0000'

        fun advance(): Char {
            if (index >= text.length) throw JsonFormatException("unexpected_end")
            return text[index++]
        }

        fun skipWhitespace() {
            while (index < text.length && text[index] in " \t\r\n") index++
        }

        fun readString(): String {
            if (advance() != '"') throw JsonFormatException("expected_string")
            val out = StringBuilder()
            while (true) {
                if (atEnd()) throw JsonFormatException("unterminated_string")
                val c = advance()
                when {
                    c == '"' -> return out.toString()
                    c == '\\' -> appendEscape(out)
                    c < ' ' -> throw JsonFormatException("control_char")
                    else -> out.append(c)
                }
            }
        }

        private fun appendEscape(out: StringBuilder) {
            if (atEnd()) throw JsonFormatException("unterminated_escape")
            when (val e = advance()) {
                '"' -> out.append('"')
                '\\' -> out.append('\\')
                '/' -> out.append('/')
                'b' -> out.append('\b')
                'f' -> out.append('\u000C')
                'n' -> out.append('\n')
                'r' -> out.append('\r')
                't' -> out.append('\t')
                'u' -> {
                    if (index + 4 > text.length) throw JsonFormatException("bad_unicode")
                    val hex = text.substring(index, index + 4)
                    val code = hex.toIntOrNull(16) ?: throw JsonFormatException("bad_unicode")
                    out.append(code.toChar())
                    index += 4
                }
                else -> throw JsonFormatException("bad_escape_$e")
            }
        }

        fun readScalar(): JsonValue {
            if (peek() == '"') return JsonValue.Str(readString())
            if (text.startsWith("true", index)) {
                index += 4
                return JsonValue.Other
            }
            if (text.startsWith("false", index)) {
                index += 5
                return JsonValue.Other
            }
            if (text.startsWith("null", index)) {
                index += 4
                return JsonValue.Other
            }
            if (peek() in "-0123456789") return readNumber()
            throw JsonFormatException("unexpected_token")
        }

        private fun readNumber(): JsonValue {
            val start = index
            if (peek() == '-') index++
            val intStart = index
            while (index < text.length && text[index] in '0'..'9') index++
            if (index == intStart) throw JsonFormatException("bad_number")
            if (text[intStart] == '0' && index - intStart > 1) throw JsonFormatException("leading_zero")
            var integer = true
            if (index < text.length && text[index] == '.') {
                integer = false
                index++
                val fracStart = index
                while (index < text.length && text[index] in '0'..'9') index++
                if (index == fracStart) throw JsonFormatException("bad_number")
            }
            if (index < text.length && (text[index] == 'e' || text[index] == 'E')) {
                integer = false
                index++
                if (index < text.length && (text[index] == '+' || text[index] == '-')) index++
                val expStart = index
                while (index < text.length && text[index] in '0'..'9') index++
                if (index == expStart) throw JsonFormatException("bad_number")
            }
            if (!integer) return JsonValue.Other
            val value = text.substring(start, index).toLongOrNull() ?: return JsonValue.Other
            return JsonValue.IntNum(value)
        }

        fun skipComposite(depth: Int) {
            if (depth > MAX_DEPTH) throw JsonFormatException("too_deep")
            val open = advance()
            val close = if (open == '{') '}' else ']'
            skipWhitespace()
            if (peek() == close) {
                advance()
                return
            }
            while (true) {
                skipWhitespace()
                if (open == '{') {
                    if (peek() != '"') throw JsonFormatException("expected_key")
                    readString()
                    skipWhitespace()
                    if (peek() != ':') throw JsonFormatException("expected_colon")
                    advance()
                    skipWhitespace()
                }
                when (peek()) {
                    '{', '[' -> skipComposite(depth + 1)
                    else -> readScalar()
                }
                skipWhitespace()
                when (peek()) {
                    ',' -> advance()
                    close -> {
                        advance()
                        return
                    }
                    else -> throw JsonFormatException("expected_separator")
                }
            }
        }
    }
}
