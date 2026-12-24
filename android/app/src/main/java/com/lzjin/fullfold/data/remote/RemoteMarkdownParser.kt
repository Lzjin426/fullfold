package com.lzjin.fullfold.data.remote

import com.lzjin.fullfold.data.ArticleBlock
import com.lzjin.fullfold.data.TextRun

/**
 * 远端条目 `files/content.md` → 阅读器 [ArticleBlock] 列表（纯 Kotlin，JVM 可测）。
 *
 * 约定：
 * - `# ` 一级标题若与条目标题相同则跳过（阅读器已单独渲染标题），其余 `#` 标题 → [ArticleBlock.Heading]；
 * - 连续文本行合并为 [ArticleBlock.Paragraph]（保留行内换行，不改写原文）；空行分段；
 * - `> ` 引用去掉引用前缀后转为段落文本；`- `/`* `/`+ `/有序列表保留前缀文本成段；
 * - 独占或行内 `![alt](files/...)` → [ArticleBlock.Figure]（`assetPath = remote-item-file://<itemId>/<path>`，
 *   `caption = alt`）；路径不在 `files/` 安全范围内或外部 URL 时保留原文本，不伪造资源、不丢正文；
 * - ``` 代码围栏按原文保留内部文本，不解释其中的 Markdown 标记；未知语法按普通段落处理，任何输入不抛异常。
 */
internal object RemoteMarkdownParser {

    private val HEADING_RE = Regex("^(#{1,6})\\s+(.*?)\\s*#*\\s*$")
    private val LIST_RE = Regex("^(?:[-*+]|\\d{1,3}[.)])\\s+")
    private val IMAGE_RE = Regex("!\\[([^\\]]*)\\]\\(([^)\\s]+)(?:\\s+\"[^\"]*\")?\\)")

    fun parse(itemId: String, title: String, contentMd: String): List<ArticleBlock> {
        val blocks = mutableListOf<ArticleBlock>()
        val paragraph = mutableListOf<String>()
        val codeLines = mutableListOf<String>()
        var inCode = false

        fun flushParagraph() {
            if (paragraph.isEmpty()) return
            val text = paragraph.joinToString("\n")
            if (text.isNotBlank()) blocks += ArticleBlock.Paragraph(listOf(TextRun(text)))
            paragraph.clear()
        }

        fun flushCode() {
            if (codeLines.isEmpty()) return
            val text = codeLines.joinToString("\n")
            if (text.isNotBlank()) blocks += ArticleBlock.Paragraph(listOf(TextRun(text)))
            codeLines.clear()
        }

        val normalized = contentMd.replace("\r\n", "\n").replace('\r', '\n')
        val trimmedTitle = title.trim()
        for (rawLine in normalized.split('\n')) {
            val trimmed = rawLine.trim()
            if (trimmed.startsWith("```")) {
                if (inCode) {
                    flushCode()
                    inCode = false
                } else {
                    flushParagraph()
                    inCode = true
                }
                continue
            }
            if (inCode) {
                codeLines += rawLine
                continue
            }
            if (trimmed.isEmpty()) {
                flushParagraph()
                continue
            }

            val heading = HEADING_RE.matchEntire(trimmed)
            if (heading != null) {
                flushParagraph()
                val level = heading.groupValues[1].length
                val text = heading.groupValues[2].trim()
                if (text.isNotEmpty() && !(level == 1 && text == trimmedTitle)) {
                    blocks += ArticleBlock.Heading(text)
                }
                continue
            }

            if (trimmed.startsWith(">")) {
                flushParagraph()
                var text = trimmed
                while (text.startsWith(">")) {
                    text = text.removePrefix(">").trimStart()
                }
                if (text.isNotEmpty()) {
                    blocks += ArticleBlock.Paragraph(listOf(TextRun(text)))
                }
                continue
            }

            if (LIST_RE.containsMatchIn(trimmed)) {
                flushParagraph()
                blocks += ArticleBlock.Paragraph(listOf(TextRun(trimmed)))
                continue
            }

            if (IMAGE_RE.containsMatchIn(trimmed)) {
                val matches = IMAGE_RE.findAll(trimmed).toList()
                val resolved = matches.map { match -> resolveImage(itemId, match) }
                if (resolved.all { it != null }) {
                    var cursor = 0
                    matches.forEachIndexed { index, match ->
                        val before = trimmed.substring(cursor, match.range.first).trim()
                        if (before.isNotEmpty()) paragraph += before
                        flushParagraph()
                        blocks += resolved[index]!!
                        cursor = match.range.last + 1
                    }
                    val after = trimmed.substring(cursor).trim()
                    if (after.isNotEmpty()) paragraph += after
                } else {
                    // 非条目内安全图片路径（如外链）：保留原文成段，不伪造。
                    paragraph += trimmed
                }
                continue
            }

            paragraph += trimmed
        }
        flushCode()
        flushParagraph()
        return blocks
    }

    private fun resolveImage(itemId: String, match: MatchResult): ArticleBlock.Figure? {
        val alt = match.groupValues[1].trim()
        val rawPath = match.groupValues[2].trim()
        val path = if (rawPath.startsWith("./")) rawPath.removePrefix("./") else rawPath
        if (rawPath.startsWith("/") || !RemoteAssetUri.isSafeItemRelativePath(path)) return null
        // Markdown 目标按 URL 编码（如 `%20`）；解码为真实文件名后再生成稳定 URI，非法编码保留原样。
        val decoded = runCatching {
            java.net.URLDecoder.decode(path.replace("+", "%2B"), Charsets.UTF_8.name())
        }.getOrDefault(path)
        if (!RemoteAssetUri.isSafeItemRelativePath(decoded)) return null
        return ArticleBlock.Figure(
            assetPath = RemoteAssetUri.itemFileUri(itemId, decoded),
            caption = alt,
        )
    }
}
