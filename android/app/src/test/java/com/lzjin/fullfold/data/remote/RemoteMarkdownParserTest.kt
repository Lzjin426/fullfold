package com.lzjin.fullfold.data.remote

import com.lzjin.fullfold.data.ArticleBlock
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RemoteMarkdownParserTest {

    private val itemId = "cap_m3mock_000007"
    private val title = "合成目录条目 #007 · 晨雾渐变样本"

    @Test
    fun parsesMockArticleTitleHeadingParagraphAndHeroFigure() {
        val md = """
            # $title

            这是 $itemId 的正文第一段：中文与 English 混排。

            ![配图](files/inline/hero.png)

            ## 第一节 · 本地优先的剪藏

            第二段（$itemId）：合成正文，保留原文。
        """.trimIndent()

        val blocks = RemoteMarkdownParser.parse(itemId, title, md)

        // H1 与标题相同被跳过，避免阅读器重复标题。
        assertTrue(blocks.none { it is ArticleBlock.Heading && it.text == title })
        val first = blocks[0] as ArticleBlock.Paragraph
        assertEquals("这是 $itemId 的正文第一段：中文与 English 混排。", first.runs.single().text)
        val figure = blocks[1] as ArticleBlock.Figure
        assertEquals("remote-item-file://$itemId/files/inline/hero.png", figure.assetPath)
        assertEquals("配图", figure.caption)
        val heading = blocks[2] as ArticleBlock.Heading
        assertEquals("第一节 · 本地优先的剪藏", heading.text)
        val second = blocks[3] as ArticleBlock.Paragraph
        assertTrue(second.runs.single().text.contains(itemId))
        assertEquals(4, blocks.size)
    }

    @Test
    fun parsesDifferentHeadingQuotesListsAndUnknownSyntaxWithoutLosingText() {
        val md = listOf(
            "# 独立标题",
            "第一行",
            "第二行",
            "",
            "> 引用一行",
            "> > 嵌套引用",
            "- 列表项一",
            "* 列表项二",
            "+ 列表项三",
            "1. 有序项",
            "---",
            "未知语法 ![坏图](../escape.png) 与 ![外链](https://example.invalid/a.png)",
            "",
        ).joinToString("\n")

        val blocks = RemoteMarkdownParser.parse(itemId, title, md)

        assertEquals(ArticleBlock.Heading("独立标题"), blocks[0])
        assertEquals("第一行\n第二行", (blocks[1] as ArticleBlock.Paragraph).runs.single().text)
        assertEquals("引用一行", (blocks[2] as ArticleBlock.Paragraph).runs.single().text)
        assertEquals("嵌套引用", (blocks[3] as ArticleBlock.Paragraph).runs.single().text)
        assertEquals("- 列表项一", (blocks[4] as ArticleBlock.Paragraph).runs.single().text)
        assertEquals("* 列表项二", (blocks[5] as ArticleBlock.Paragraph).runs.single().text)
        assertEquals("+ 列表项三", (blocks[6] as ArticleBlock.Paragraph).runs.single().text)
        assertEquals("1. 有序项", (blocks[7] as ArticleBlock.Paragraph).runs.single().text)
        assertEquals("---\n未知语法 ![坏图](../escape.png) 与 ![外链](https://example.invalid/a.png)", (blocks[8] as ArticleBlock.Paragraph).runs.single().text)
        assertTrue(blocks.none { it is ArticleBlock.Figure })
        assertEquals(9, blocks.size)
    }

    @Test
    fun parsesInlineAndMultipleImagesAsFiguresWithCaption() {
        val md = "前文 ![图一](files/inline/a.png) 中段 ![图二](files/inline/b%20c.png \"标题\") 后文"

        val blocks = RemoteMarkdownParser.parse(itemId, title, md)

        assertEquals(5, blocks.size)
        assertEquals("前文", (blocks[0] as ArticleBlock.Paragraph).runs.single().text)
        val fig1 = blocks[1] as ArticleBlock.Figure
        assertEquals("remote-item-file://$itemId/files/inline/a.png", fig1.assetPath)
        assertEquals("图一", fig1.caption)
        assertEquals("中段", (blocks[2] as ArticleBlock.Paragraph).runs.single().text)
        val fig2 = blocks[3] as ArticleBlock.Figure
        assertEquals("remote-item-file://$itemId/files/inline/b%20c.png", fig2.assetPath)
        assertEquals("图二", fig2.caption)
        assertEquals("后文", (blocks[4] as ArticleBlock.Paragraph).runs.single().text)
    }

    @Test
    fun preservesCodeFenceTextWithoutInterpretingMarkdown() {
        val md = "```\n# 代码里的井号\n![x](files/inline/not-an-image.png)\n```\n正文"

        val blocks = RemoteMarkdownParser.parse(itemId, title, md)

        assertEquals(2, blocks.size)
        val code = blocks[0] as ArticleBlock.Paragraph
        assertEquals("# 代码里的井号\n![x](files/inline/not-an-image.png)", code.runs.single().text)
        assertEquals("正文", (blocks[1] as ArticleBlock.Paragraph).runs.single().text)
        assertTrue(blocks.none { it is ArticleBlock.Heading || it is ArticleBlock.Figure })
    }

    @Test
    fun handlesEmptyBlankAndMalformedInputWithoutCrashing() {
        assertTrue(RemoteMarkdownParser.parse(itemId, title, "").isEmpty())
        assertTrue(RemoteMarkdownParser.parse(itemId, title, "  \n\t\n").isEmpty())
        val malformed = "![未闭合(files/inline/a.png\n###\n#\n![](files/inline/empty-alt.png)"
        val blocks = RemoteMarkdownParser.parse(itemId, title, malformed)
        assertTrue(blocks.isNotEmpty())
        val figure = blocks.filterIsInstance<ArticleBlock.Figure>().single()
        assertEquals("remote-item-file://$itemId/files/inline/empty-alt.png", figure.assetPath)
        assertEquals("", figure.caption)
        assertFalse(blocks.any { it is ArticleBlock.Heading })
    }
}
