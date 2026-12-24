package com.lzjin.fullfold.data

/**
 * 5 篇 100% 合成的中文剪藏演示正文。
 *
 * 作者、来源、日期、文章与批注均为虚构占位内容，不含真实用户数据、链接或版权素材。
 * 图片仅复用随包展示图，批注只读展示，不提供编辑或删除入口。
 */
internal object DemoClipData {

    private fun asset(fileName: String) = DemoGalleryData.assetPath(fileName)

    private fun r(text: String) = TextRun(text = text)

    private fun mark(text: String, tone: HighlightTone, annotationIndex: Int) =
        TextRun(text = text, tone = tone, annotationIndex = annotationIndex)

    private fun p(vararg runs: TextRun) = ArticleBlock.Paragraph(runs.toList())

    private fun h(text: String) = ArticleBlock.Heading(text)

    private fun figure(fileName: String, caption: String) =
        ArticleBlock.Figure(assetPath = asset(fileName), caption = caption)

    private fun pair(
        leftFile: String,
        leftCaption: String,
        rightFile: String,
        rightCaption: String,
    ) = ArticleBlock.Pair(
        leftAsset = asset(leftFile),
        leftCaption = leftCaption,
        rightAsset = asset(rightFile),
        rightCaption = rightCaption,
    )

    val articles: List<ClipArticle> = listOf(
        ClipArticle(
            id = "clip_breathing_archive",
            title = "把家变成一间可呼吸的档案馆",
            source = "示例周刊",
            author = "林屿",
            publishedAt = "2026-11-18",
            coverAsset = asset("cover_architecture.jpg"),
            folderName = "空间整理",
            summary = "从一只抽屉和十二张照片开始，把收藏从堆积变成一种轻盈的日常练习。",
            tags = listOf("空间", "收纳", "生活"),
            readingMinutes = 4,
            blocks = listOf(
                h("先给回忆留一个位置"),
                p(
                    r("我们总以为收藏是为了记住，后来才发现，好的收藏其实是在帮我们练习忘记——忘记那些不重要的噪音，只留下真正让生活发亮的片段。"),
                    mark(
                        "整理不是把东西藏起来，而是给每一件物品决定一个「回来」的位置。",
                        HighlightTone.YELLOW,
                        1,
                    ),
                    r("当一张照片、一段文字或一张票根有了固定的落点，家就不再是堆放回忆的仓库，而是一间可以慢慢呼吸的档案馆。"),
                ),
                p(
                    r("我给自己定了一个很小的规矩：每个季度只保留十二张「会再看一眼」的照片，把它们按光线、颜色和当时的心情排成三行。剩下的不急着删除，只是移进一个不再打开的抽屉，让时间替我做第二次筛选。"),
                ),
                figure(
                    "web_12_wood_spiral.webp",
                    "木梯盘旋而上，把垂直方向的光一层层收进家里。",
                ),
                pair(
                    "web_03_three_windows.webp",
                    "三扇窗把午后的光切成三段，像为房间装上一只缓慢的钟。",
                    "web_11_white_gallery.webp",
                    "留白的墙面不急着被填满，它替下一次展览预留了呼吸。",
                ),
                h("给空白留一把椅子"),
                p(
                    r("很多人把整理理解成收纳技巧，于是买了更多盒子、标签和隔板，房间却越来越拥挤。真正有效的改变往往相反：先决定哪些东西值得被看见，再为它们安排光、距离和一点空白。"),
                    mark(
                        "留白不是空，它是给下一次相遇预留的座位。",
                        HighlightTone.BLUE,
                        2,
                    ),
                    r("当柜面只放三件最常拿起的物品，其余的都退到安静的角落，家才开始有了自己的节奏。"),
                ),
                p(
                    r("现在，每个周日傍晚我会在窗边坐十分钟，只做一件事：看看这一周留下了什么，又有什么可以轻轻放下。收藏不再是一项任务，而是一种提醒——我们正在认真地过怎样的生活。"),
                ),
            ),
            annotations = listOf(
                Annotation(
                    index = 1,
                    tone = HighlightTone.YELLOW,
                    quote = "整理不是把东西藏起来，而是给每一件物品决定一个「回来」的位置。",
                    note = "把「收纳」换成「归位」，是对待回忆更温和的方式；位置本身就是一种记忆线索。",
                ),
                Annotation(
                    index = 2,
                    tone = HighlightTone.BLUE,
                    quote = "留白不是空，它是给下一次相遇预留的座位。",
                    note = "空间里的空白和阅读里的停顿一样，都是内容的一部分。",
                ),
            ),
        ),
        ClipArticle(
            id = "clip_digital_minus",
            title = "从一张桌面开始：数字收藏的减法",
            source = "纸飞机研究所",
            author = "周见山",
            publishedAt = "2026-11-02",
            coverAsset = asset("cover_typography_grid.jpg"),
            folderName = "数字生活",
            summary = "当收藏夹越来越满，我们真正需要的也许不是更大的空间，而是一条能回看的线索。",
            tags = listOf("数字生活", "整理", "方法"),
            readingMinutes = 3,
            blocks = listOf(
                h("先清空，再决定留下什么"),
                p(
                    r("过去几年，我的收藏夹像一间没有门的储藏室：文章、截图、灵感链接一层层叠上去，真正回看的却不到十分之一。某天下午，我索性把整张桌面清空，只留下一张白纸和一支笔。"),
                ),
                p(
                    mark(
                        "收藏的尽头不是拥有更多，而是更清楚地知道自己为什么留下。",
                        HighlightTone.BLUE,
                        1,
                    ),
                    r("于是我不再问「以后会不会有用」，而是问「它能不能解释我正在想的事」。这个更严格的问题，让大多数链接在第一轮就被放了回去。"),
                ),
                figure(
                    "web_31_mono_blocks.webp",
                    "把功能相近的模块叠在一起，边界反而更清楚。",
                ),
                h("给每一条收藏一个出口"),
                p(
                    r("我给收藏设置了三个出口：今天要读、这周要整理、值得长期保存。前两类必须带一个具体动作，否则就留在「未读」里自然过期。长期保存的内容则要写下一句话，说明它为何值得回来。"),
                ),
                p(
                    r("这样一来，收藏不再是终点，而是一条可以回看的线索。每隔两周，我会沿着这条线索重读一次，删掉已经不再重要的部分，也把真正有用的句子抄进手边的小本子。"),
                ),
                pair(
                    "web_07_tatami_morning.webp",
                    "清晨的桌面只需要一束光和一本书。",
                    "web_37_cobalt_window.webp",
                    "窗框像一个天然的取景器，把杂乱的世界挡在外面。",
                ),
                p(
                    r("数字工具并没有让记忆变得更容易，它只是放大了我们的选择。选择少一点、留下慢一点，一张干净的桌面就足以装下真正重要的东西。"),
                ),
            ),
            annotations = listOf(
                Annotation(
                    index = 1,
                    tone = HighlightTone.BLUE,
                    quote = "收藏的尽头不是拥有更多，而是更清楚地知道自己为什么留下。",
                    note = "把收藏标准从「有没有用」换成「能不能解释当下」，数量自然会降下来。",
                ),
            ),
        ),
        ClipArticle(
            id = "clip_color_city",
            title = "颜色如何记住一座城市",
            source = "色彩笔记",
            author = "苏岚",
            publishedAt = "2026-10-21",
            coverAsset = asset("cover_ocean_glass.jpg"),
            folderName = "色彩观察",
            summary = "墙面的橙、海面的蓝与黄昏的紫，如何在记忆里替一座城市标注坐标。",
            tags = listOf("色彩", "城市", "观察"),
            readingMinutes = 4,
            blocks = listOf(
                p(
                    r("每座城市都有一张隐形的色卡。刚抵达时，我们记住的是明信片上的地标；住得久了，真正留在脑海里的却是某些具体颜色——一面被海风磨旧的蓝墙，一段在傍晚变橙的石阶。"),
                ),
                p(
                    mark(
                        "颜色不是装饰，它是城市写给记忆的索引。",
                        HighlightTone.YELLOW,
                        1,
                    ),
                    r("当我在另一座城市看到相似的粉与青，熟悉的街道会先于名字浮上来，仿佛身体比头脑更早认出了那里。"),
                ),
                figure(
                    "web_33_pink_cyan_split.webp",
                    "粉与青在转角处相遇，像一句没有说完的问候。",
                ),
                h("同一种蓝，有不同的温度"),
                p(
                    r("海边的蓝带着盐分，明亮而轻；夜里的蓝则更沉，像被路灯和潮声一起压低。把同色系的不同片段并排放在一起，我慢慢能分辨一座城市的湿度、光线和作息。"),
                ),
                p(
                    mark(
                        "我们拍下的从来不只是颜色，而是颜色出现时，我们正站在哪里。",
                        HighlightTone.BLUE,
                        2,
                    ),
                    r("这大概也是整理图库的乐趣：当零散的照片被整理成组，城市开始以另一条线索重新显影。"),
                ),
                pair(
                    "web_20_glazed_pots.webp",
                    "陶罐表面的釉色，是光与温度留下的第二层颜色。",
                    "web_27_green_orange_wall.webp",
                    "互补色并排时，两种颜色都会显得更响亮。",
                ),
                p(
                    r("下次出门，不妨先不看地图，只记下今天遇到的三种颜色。等回到家里把它们放在一起，你会发现，这座城市已经悄悄在色卡上写好了自己的名字。"),
                ),
            ),
            annotations = listOf(
                Annotation(
                    index = 1,
                    tone = HighlightTone.YELLOW,
                    quote = "颜色不是装饰，它是城市写给记忆的索引。",
                    note = "颜色比地名更早进入记忆，它属于身体经验，不只是视觉装饰。",
                ),
                Annotation(
                    index = 2,
                    tone = HighlightTone.BLUE,
                    quote = "我们拍下的从来不只是颜色，而是颜色出现时，我们正站在哪里。",
                    note = "把颜色和位置一起记下，图库才会从素材堆变成可回看的城市笔记。",
                ),
            ),
        ),
        ClipArticle(
            id = "clip_waiting_camera",
            title = "在旧相机里重新理解等待",
            source = "慢速摄影",
            author = "陈放",
            publishedAt = "2026-10-09",
            coverAsset = asset("web_10_museum_grid.webp"),
            folderName = "摄影笔记",
            summary = "慢下来按一次快门，等待本身也成了照片的一部分。",
            tags = listOf("摄影", "等待", "观察"),
            readingMinutes = 3,
            blocks = listOf(
                p(
                    r("旧相机每次按快门都要等上几秒，那几秒里，世界并没有停下来等你。起初我很不习惯，总觉得错过了最好的瞬间；后来才发现，正是这段不能撤销的等待，让观察重新变得郑重。"),
                ),
                p(
                    r("我开始在出门前先想清楚要等什么：等云移到屋顶后面，等最后一班车驶过窗口，等风把树影吹得再斜一点。等待把拍照从「按一下」变成「站一会儿」，照片也因此在按下之前就已经成型。"),
                ),
                figure(
                    "web_48_violet_dusk.webp",
                    "暮色从暖橙过渡到紫罗兰，快门只是替这段变化留了一张便签。",
                ),
                h("不确定，也是一种构图"),
                p(
                    r("有时等了很久，期待的瞬间并没有出现，画面却给出了别的答案：一只误入镜头的鸟、一片突然暗下来的云、一个在背景里停下的陌生人。"),
                    mark(
                        "按下快门前的那段空白，不是浪费，而是让画面自己长出方向的时间。",
                        HighlightTone.BLUE,
                        1,
                    ),
                    r("学会接受不确定之后，我反而更愿意把相机带出门。"),
                ),
                pair(
                    "web_25_brick_seam.webp",
                    "砖缝的纹理在斜光里变得立体，像潮水退去后的岸线。",
                    "web_53_balcony_rhythm.webp",
                    "阳台的光影每过十分钟就换一种排法。",
                ),
                p(
                    r("如今我不再计算一卷胶片能拍多少张，只关心自己有没有真正看见。等待并没有让照片变少，它只是让每一次按下快门，都更像一次认真的点头。"),
                ),
            ),
            annotations = listOf(
                Annotation(
                    index = 1,
                    tone = HighlightTone.BLUE,
                    quote = "按下快门前的那段空白，不是浪费，而是让画面自己长出方向的时间。",
                    note = "等待不是空白，它是在给画面留出发生的空间。",
                ),
            ),
        ),
        ClipArticle(
            id = "clip_small_green_light",
            title = "小空间里的绿意与光",
            source = "日常观察",
            author = "许知微",
            publishedAt = "2026-09-27",
            coverAsset = asset("web_28_stripe_facade.webp"),
            folderName = "居住日常",
            summary = "几盆绿植、一块旧木板和一束斜光，足以让狭小的房间重新呼吸。",
            tags = listOf("空间", "植物", "日常"),
            readingMinutes = 3,
            blocks = listOf(
                p(
                    r("住在朝北的小房间里，我曾经以为阳光是一种奢侈品。直到把书桌挪到窗边、把几盆耐阴植物摆在光线会经过的位置，才发现小空间并不缺光，缺的只是让光停留下来的安排。"),
                ),
                p(
                    mark(
                        "让植物活下来的不是精心照料，而是每天都会经过的那一点点日常。",
                        HighlightTone.YELLOW,
                        1,
                    ),
                    r("浇水、转盆、擦去叶面的灰，这些动作小得几乎不值一提，却给房间定下了稳定的时间感。"),
                ),
                figure(
                    "web_17_green_glass.webp",
                    "绿玻璃把午后的光滤成薄荷色，落在桌角也落在叶面上。",
                ),
                h("一平方米的秩序"),
                p(
                    r("空间越小，每一件物品越需要说明自己的位置。我用一块旧木板把花盆垫高，让叶子和桌面之间留出空隙；又给窗帘换上加厚的一层，在下午挡住过强的热气。"),
                ),
                p(
                    mark(
                        "所谓舒适，大概就是光知道该落在哪里，而人知道下一步该往哪里走。",
                        HighlightTone.BLUE,
                        2,
                    ),
                    r("当视线不再被杂物绊住，房间会显得比实际更大一些。"),
                ),
                pair(
                    "web_14_golden_arcade.webp",
                    "连续拱券把光引入深处，像一首安静的复调。",
                    "web_02_clay_sunlight.webp",
                    "粗糙墙面把下午的光揉成柔和的金色。",
                ),
                p(
                    r("现在每天出门前，我会在门口回头看一眼：叶片朝着光，桌面留着一小块空白，昨晚没读完的书停在原地。小空间没有变得更宽，却更像一个愿意回来的地方。"),
                ),
            ),
            annotations = listOf(
                Annotation(
                    index = 1,
                    tone = HighlightTone.YELLOW,
                    quote = "让植物活下来的不是精心照料，而是每天都会经过的那一点点日常。",
                    note = "照料植物的规律，也会慢慢变成照料生活的规律。",
                ),
                Annotation(
                    index = 2,
                    tone = HighlightTone.BLUE,
                    quote = "所谓舒适，大概就是光知道该落在哪里，而人知道下一步该往哪里走。",
                    note = "把「光落在哪里」与「下一步往哪走」放在一起看，空间的秩序就清楚了。",
                ),
            ),
        ),
    )

    fun summaryOf(article: ClipArticle): ClipSummary = ClipSummary(
        id = article.id,
        title = article.title,
        source = article.source,
        author = article.author,
        publishedAt = article.publishedAt,
        coverAsset = article.coverAsset,
        folderName = article.folderName,
        summary = article.summary,
        tags = article.tags,
        highlightCount = article.highlightCount,
        readingMinutes = article.readingMinutes,
    )

    fun summarySearchText(summary: ClipSummary, article: ClipArticle): String = buildString {
        append(summary.title).append(' ')
        append(summary.source).append(' ')
        append(summary.author).append(' ')
        append(summary.folderName).append(' ')
        append(summary.summary).append(' ')
        append(summary.tags.joinToString(" ")).append(' ')
        append(article.searchableText())
    }
}
