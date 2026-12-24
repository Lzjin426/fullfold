package com.lzjin.fullfold.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.BaselineShift
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.composables.icons.lucide.ArrowLeft
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.Lock
import com.composables.icons.lucide.Lucide
import com.lzjin.fullfold.MainViewModel
import com.lzjin.fullfold.R
import com.lzjin.fullfold.data.Annotation
import com.lzjin.fullfold.data.ArticleBlock
import com.lzjin.fullfold.data.ClipArticle
import com.lzjin.fullfold.data.HighlightTone
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.data.TextRun
import com.lzjin.fullfold.ui.components.AssetImage
import com.lzjin.fullfold.ui.components.CacheStateChip
import com.lzjin.fullfold.ui.components.FfCard
import com.lzjin.fullfold.ui.components.FfHorizontalDivider
import com.lzjin.fullfold.ui.components.IconActionButton
import com.lzjin.fullfold.ui.components.LoadingState
import com.lzjin.fullfold.ui.components.ReadOnlyBadge
import com.lzjin.fullfold.ui.components.ReadOnlyTrashNotice
import com.lzjin.fullfold.ui.components.formatDate
import com.lzjin.fullfold.ui.theme.FullfoldColors
import com.lzjin.fullfold.ui.theme.FullfoldTheme

/** 全屏只读阅读器（手机与搜索入口使用，带返回按钮）。 */
@Composable
fun ReaderScreen(
    clipId: String,
    viewModel: MainViewModel,
    onBack: () -> Unit,
) {
    ReaderPane(
        clipId = clipId,
        viewModel = viewModel,
        onBack = onBack,
        modifier = Modifier
            .fillMaxSize()
            .background(FullfoldTheme.colors.background),
    )
}

/**
 * 只读阅读器主体：全屏或平板剪藏分栏右侧共用。
 * 版式对齐 v3：标题、来源/作者/日期、封面、正文 15sp/1.75 行高、图注与只读批注块。
 */
@Composable
fun ReaderPane(
    clipId: String,
    viewModel: MainViewModel,
    onBack: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val colors = FullfoldTheme.colors
    var clip by remember(clipId) { mutableStateOf<ClipArticle?>(null) }
    LaunchedEffect(clipId) {
        clip = viewModel.loadClip(clipId)
    }

    val scrollState = rememberScrollState()
    val railScrollState = rememberScrollState()
    val progress by remember {
        derivedStateOf {
            if (scrollState.maxValue > 0) {
                scrollState.value.toFloat() / scrollState.maxValue.toFloat()
            } else {
                0f
            }
        }
    }

    BoxWithConstraints(
        modifier = modifier
            .fillMaxSize()
            .background(colors.background),
    ) {
        val sideRail = maxWidth >= 1000.dp
        val contentHorizontalPadding = if (maxWidth >= 600.dp) 32.dp else 20.dp
        val article = clip

        Column(modifier = Modifier.fillMaxSize()) {
            ReaderTopBar(
                progress = progress,
                onBack = onBack,
            )

            when {
                article == null -> LoadingState(
                    modifier = Modifier
                        .weight(1f)
                        .padding(top = 56.dp),
                )

                sideRail -> Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f),
                ) {
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxHeight()
                            .navigationBarsPadding(),
                        contentAlignment = Alignment.TopCenter,
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxHeight()
                                .widthIn(max = 780.dp)
                                .verticalScroll(scrollState)
                                .padding(horizontal = 36.dp),
                        ) {
                            ArticleBody(
                                article = article,
                                showAnnotationsAtBottom = false,
                            )
                        }
                    }
                    Box(
                        modifier = Modifier
                            .width(1.dp)
                            .fillMaxHeight()
                            .background(colors.border),
                    )
                    AnnotationRail(
                        annotations = article.annotations,
                        modifier = Modifier
                            .width(316.dp)
                            .fillMaxHeight()
                            .background(colors.surfaceSecondary)
                            .navigationBarsPadding()
                            .verticalScroll(railScrollState),
                    )
                }

                else -> Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f)
                        .navigationBarsPadding(),
                    contentAlignment = Alignment.TopCenter,
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .verticalScroll(scrollState)
                            .padding(horizontal = contentHorizontalPadding),
                    ) {
                        Column(
                            modifier = Modifier
                                .widthIn(max = 720.dp)
                                .fillMaxWidth()
                                .align(Alignment.CenterHorizontally),
                        ) {
                            ArticleBody(
                                article = article,
                                showAnnotationsAtBottom = true,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ReaderTopBar(
    progress: Float,
    onBack: (() -> Unit)?,
) {
    val colors = FullfoldTheme.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(colors.background)
            .statusBarsPadding(),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = if (onBack != null) 8.dp else 18.dp, end = 14.dp)
                .height(56.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (onBack != null) {
                IconActionButton(
                    icon = Lucide.ArrowLeft,
                    contentDescription = stringResource(R.string.reader_back),
                    onClick = onBack,
                    size = 40.dp,
                    iconSize = 20.dp,
                    background = Color.Transparent,
                    tint = colors.textPrimary,
                )
                Spacer(Modifier.width(4.dp))
            }
            Text(
                text = stringResource(R.string.reader_title),
                style = FullfoldTheme.type.itemTitle.copy(fontWeight = FontWeight.SemiBold),
                color = colors.textPrimary,
                modifier = Modifier.weight(1f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            ReadOnlyBadge(text = stringResource(R.string.read_only))
        }
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(2.dp)
                .background(colors.divider),
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth(progress.coerceIn(0f, 1f))
                    .fillMaxHeight()
                    .background(colors.accent),
            )
        }
    }
}

@Composable
private fun ArticleBody(
    article: ClipArticle,
    showAnnotationsAtBottom: Boolean,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 16.dp),
    ) {
        if (article.status == ItemStatus.TRASHED) {
            ReadOnlyTrashNotice(
                text = stringResource(R.string.trash_note_clip),
                modifier = Modifier.padding(bottom = 16.dp),
            )
        }
        Text(
            text = article.title,
            style = FullfoldTheme.type.pageTitle.copy(
                fontSize = 24.sp,
                lineHeight = 32.sp,
                letterSpacing = (-0.4).sp,
            ),
            color = colors.textPrimary,
        )
        Spacer(Modifier.height(8.dp))
        val publishedDate = formatDate(article.publishedAt)
        val byline = when {
            article.author.isNotBlank() -> stringResource(
                R.string.reader_byline,
                article.author,
                article.source,
                publishedDate,
            )
            article.source.isNotBlank() -> stringResource(
                R.string.reader_source_date,
                article.source,
                publishedDate,
            )
            else -> publishedDate
        }
        if (byline.isNotBlank()) {
            Text(
                text = byline,
                style = FullfoldTheme.type.smallBody,
                color = colors.textSecondary,
            )
            Spacer(Modifier.height(12.dp))
        }

        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier
                    .clip(radii.capsuleShape)
                    .background(colors.accentSoft)
                    .padding(horizontal = 9.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Icon(
                    imageVector = Lucide.Folder,
                    contentDescription = null,
                    tint = colors.accentStrong,
                    modifier = Modifier.size(12.dp),
                )
                Text(
                    text = article.folderName,
                    style = FullfoldTheme.type.micro,
                    color = colors.accentStrong,
                    maxLines = 1,
                )
            }
            if (shouldShowReadingMinutes(article.readingMinutes)) {
                Text(
                    text = stringResource(R.string.reading_minutes, article.readingMinutes),
                    style = FullfoldTheme.type.micro,
                    color = colors.textTertiary,
                    maxLines = 1,
                )
            }
            CacheStateChip(state = article.cacheState, showCached = true)
        }
        if (shouldShowArticleCover(article.coverAsset)) {
            Spacer(Modifier.height(16.dp))
            AssetImage(
                assetPath = article.coverAsset,
                contentDescription = stringResource(R.string.cd_clip_cover, article.title),
                modifier = Modifier
                    .fillMaxWidth()
                    .aspectRatio(16f / 10f),
                contentScale = ContentScale.Crop,
                cornerRadius = radii.card,
                maxDecodePx = 1080,
            )
            Spacer(Modifier.height(20.dp))
            FfHorizontalDivider()
            Spacer(Modifier.height(22.dp))
        } else {
            // 无真实封面（远端 catalog 文章无 preview）：不渲染空白占位框，直接接正文。
            Spacer(Modifier.height(22.dp))
        }

        article.blocks.forEachIndexed { index, block ->
            when (block) {
                is ArticleBlock.Heading -> {
                    Text(
                        text = block.text,
                        style = FullfoldTheme.type.sectionTitle,
                        color = colors.textPrimary,
                    )
                    Spacer(Modifier.height(12.dp))
                }

                is ArticleBlock.Paragraph -> {
                    Text(
                        text = buildParagraph(block.runs, colors),
                        style = FullfoldTheme.type.body,
                        color = colors.textPrimary,
                    )
                    Spacer(Modifier.height(18.dp))
                }

                is ArticleBlock.Figure -> {
                    AssetImage(
                        assetPath = block.assetPath,
                        contentDescription = block.caption,
                        modifier = Modifier
                            .fillMaxWidth()
                            .aspectRatio(16f / 10f),
                        contentScale = ContentScale.Crop,
                        cornerRadius = radii.card,
                        maxDecodePx = 1080,
                    )
                    Spacer(Modifier.height(8.dp))
                    Text(
                        text = block.caption,
                        style = FullfoldTheme.type.caption,
                        color = colors.textTertiary,
                    )
                    Spacer(Modifier.height(22.dp))
                }

                is ArticleBlock.Pair -> {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        PairFigure(
                            assetPath = block.leftAsset,
                            caption = block.leftCaption,
                            modifier = Modifier.weight(1f),
                        )
                        PairFigure(
                            assetPath = block.rightAsset,
                            caption = block.rightCaption,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    Spacer(Modifier.height(22.dp))
                }
            }

            if (index == article.blocks.lastIndex) {
                Spacer(Modifier.height(6.dp))
            }
        }

        FfHorizontalDivider()
        Spacer(Modifier.height(20.dp))
        Column(
            modifier = Modifier.fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                text = stringResource(R.string.reader_end_mark),
                style = FullfoldTheme.type.eyebrow,
                color = colors.textTertiary,
            )
            Spacer(Modifier.height(8.dp))
            Text(
                text = stringResource(R.string.reader_demo_footer),
                style = FullfoldTheme.type.caption,
                color = colors.textTertiary,
                textAlign = TextAlign.Center,
            )
        }

        if (showAnnotationsAtBottom) {
            Spacer(Modifier.height(26.dp))
            AnnotationsSection(article.annotations)
        }
        Spacer(Modifier.height(40.dp))
    }
}

@Composable
private fun PairFigure(
    assetPath: String,
    caption: String,
    modifier: Modifier = Modifier,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    Column(modifier = modifier) {
        AssetImage(
            assetPath = assetPath,
            contentDescription = caption,
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(16f / 10f),
            contentScale = ContentScale.Crop,
            cornerRadius = radii.card,
            maxDecodePx = 720,
        )
        Spacer(Modifier.height(7.dp))
        Text(
            text = caption,
            style = FullfoldTheme.type.micro,
            color = colors.textTertiary,
        )
    }
}

private fun buildParagraph(
    runs: List<TextRun>,
    colors: FullfoldColors,
): AnnotatedString = buildAnnotatedString {
    runs.forEach { run ->
        if (run.tone == null) {
            append(run.text)
        } else {
            val (background, foreground) = when (run.tone) {
                HighlightTone.YELLOW -> colors.highlightYellow to colors.highlightYellowText
                HighlightTone.BLUE -> colors.highlightBlue to colors.highlightBlueText
            }
            withStyle(
                SpanStyle(
                    background = background,
                    color = foreground,
                ),
            ) {
                append(run.text)
            }
            val annotationIndex = run.annotationIndex
            if (annotationIndex != null) {
                withStyle(
                    SpanStyle(
                        color = colors.accentStrong,
                        fontWeight = FontWeight.SemiBold,
                        fontSize = 10.sp,
                        baselineShift = BaselineShift.Superscript,
                    ),
                ) {
                    append(annotationIndex.toString())
                }
            }
        }
    }
}

@Composable
private fun AnnotationsSection(
    annotations: List<Annotation>,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(28.dp)
                    .clip(CircleShape)
                    .background(colors.accentSoft),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Lucide.Lock,
                    contentDescription = null,
                    tint = colors.accentStrong,
                    modifier = Modifier.size(14.dp),
                )
            }
            Text(
                text = stringResource(R.string.reader_annotations_title),
                style = FullfoldTheme.type.sectionTitle,
                color = colors.textPrimary,
            )
            Text(
                text = stringResource(R.string.count_annotations, annotations.size),
                style = FullfoldTheme.type.micro,
                color = colors.accentStrong,
                modifier = Modifier
                    .clip(radii.capsuleShape)
                    .background(colors.accentSoft)
                    .padding(horizontal = 8.dp, vertical = 3.dp),
                maxLines = 1,
            )
        }
        Spacer(Modifier.height(6.dp))
        Text(
            text = stringResource(R.string.reader_annotations_caption),
            style = FullfoldTheme.type.caption,
            color = colors.textSecondary,
        )
        Spacer(Modifier.height(12.dp))
        annotations.forEach { annotation ->
            AnnotationCard(annotation = annotation)
            Spacer(Modifier.height(10.dp))
        }
    }
}

@Composable
private fun AnnotationRail(
    annotations: List<Annotation>,
    modifier: Modifier = Modifier,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    Column(
        modifier = modifier.padding(horizontal = 20.dp, vertical = 24.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(28.dp)
                    .clip(CircleShape)
                    .background(colors.accentSoft),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Lucide.Lock,
                    contentDescription = null,
                    tint = colors.accentStrong,
                    modifier = Modifier.size(14.dp),
                )
            }
            Text(
                text = stringResource(R.string.reader_annotations_title),
                style = FullfoldTheme.type.sectionTitle,
                color = colors.textPrimary,
            )
            Spacer(Modifier.weight(1f))
            Text(
                text = stringResource(R.string.count_annotations, annotations.size),
                style = FullfoldTheme.type.micro,
                color = colors.accentStrong,
                modifier = Modifier
                    .clip(radii.capsuleShape)
                    .background(colors.accentSoft)
                    .padding(horizontal = 8.dp, vertical = 3.dp),
                maxLines = 1,
            )
        }
        Spacer(Modifier.height(6.dp))
        Text(
            text = stringResource(R.string.reader_annotations_caption),
            style = FullfoldTheme.type.caption,
            color = colors.textSecondary,
        )
        Spacer(Modifier.height(14.dp))
        annotations.forEach { annotation ->
            AnnotationCard(annotation = annotation)
            Spacer(Modifier.height(10.dp))
        }
        Spacer(Modifier.height(8.dp))
        Text(
            text = stringResource(R.string.reader_demo_footer),
            style = FullfoldTheme.type.caption,
            color = colors.textTertiary,
        )
    }
}

@Composable
private fun AnnotationCard(
    annotation: Annotation,
) {
    val colors = FullfoldTheme.colors
    val radii = FullfoldTheme.radii
    val toneBar: Color
    val toneSoft: Color
    val toneText: Color
    when (annotation.tone) {
        HighlightTone.YELLOW -> {
            toneBar = colors.annotationYellow
            toneSoft = colors.highlightYellow
            toneText = colors.highlightYellowText
        }

        HighlightTone.BLUE -> {
            toneBar = colors.annotationBlue
            toneSoft = colors.highlightBlue
            toneText = colors.highlightBlueText
        }
    }

    FfCard(
        modifier = Modifier.fillMaxWidth(),
        shape = radii.cardShape,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(IntrinsicSize.Min),
        ) {
            Box(
                modifier = Modifier
                    .width(3.dp)
                    .fillMaxHeight()
                    .background(toneBar),
            )
            Column(
                modifier = Modifier
                    .weight(1f)
                    .padding(horizontal = 13.dp, vertical = 12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier
                            .size(22.dp)
                            .clip(CircleShape)
                            .background(toneBar.copy(alpha = 0.2f)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = annotation.index.toString(),
                            style = FullfoldTheme.type.micro,
                            color = colors.textPrimary,
                        )
                    }
                    Spacer(Modifier.width(8.dp))
                    Text(
                        text = stringResource(R.string.reader_annotation_number, annotation.index),
                        style = FullfoldTheme.type.label,
                        color = colors.textPrimary,
                        modifier = Modifier.weight(1f),
                        maxLines = 1,
                    )
                    Row(
                        modifier = Modifier
                            .clip(radii.capsuleShape)
                            .background(colors.surfaceSecondary)
                            .padding(horizontal = 7.dp, vertical = 3.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(3.dp),
                    ) {
                        Icon(
                            imageVector = Lucide.Lock,
                            contentDescription = null,
                            tint = colors.textTertiary,
                            modifier = Modifier.size(10.dp),
                        )
                        Text(
                            text = stringResource(R.string.read_only),
                            style = FullfoldTheme.type.micro,
                            color = colors.textSecondary,
                            maxLines = 1,
                        )
                    }
                }
                Spacer(Modifier.height(10.dp))
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(radii.tinyShape)
                        .background(toneSoft)
                        .padding(horizontal = 10.dp, vertical = 8.dp),
                ) {
                    Text(
                        text = stringResource(R.string.reader_annotation_quote, annotation.quote),
                        style = FullfoldTheme.type.smallBody,
                        color = toneText,
                    )
                }
                Spacer(Modifier.height(10.dp))
                Text(
                    text = annotation.note,
                    style = FullfoldTheme.type.bodyCompact,
                    color = colors.textPrimary,
                )
            }
        }
    }
}
