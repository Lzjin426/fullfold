package com.lzjin.fullfold.data

import kotlinx.coroutines.flow.Flow

/**
 * 只读资料库数据入口。
 *
 * 页面只依赖本接口的语义，不接触 assets、文件或网络细节：
 * - 列表与统计以 [Flow] 暴露，后续替换为远端只读实现时可从缓存或网络持续推送；
 * - 单条详情与搜索是挂起函数，便于后续换成异步请求；
 * - 当前 [DemoLibraryRepository] 读取随包合成演示数据，不联网、不写入用户目录。
 */
interface LibraryRepository {

    /** 资料库展示名。 */
    val libraryName: String

    /** 图库统计（素材数量、视频数、收藏数、文件夹数与演示文件体积）。 */
    fun observeGalleryStats(): Flow<GalleryStats>

    /** 侧栏、筛选与设置页共用的只读元信息。 */
    fun observeLibraryMeta(): Flow<LibraryMeta>

    /** 按文件夹、收藏与标签筛选图库条目；筛选在数据层完成，返回稳定顺序。 */
    fun observeGallery(filter: GalleryFilter = GalleryFilter()): Flow<List<GalleryItem>>

    /** 剪藏摘要列表，按发布时间倒序。 */
    fun observeClips(): Flow<List<ClipSummary>>

    /** 单条图库详情；条目不存在时返回 null。 */
    suspend fun galleryItem(id: String): GalleryItem?

    /** 单篇剪藏正文与只读批注；不存在时返回 null。 */
    suspend fun clip(id: String): ClipArticle?

    /** 在标题、标签、正文与来源中实时检索，结果受 [scope] 限制。 */
    suspend fun search(query: String, scope: SearchScope = SearchScope.ALL): SearchResults

    /** 预留的刷新入口；演示实现为空操作。 */
    suspend fun refresh()
}
