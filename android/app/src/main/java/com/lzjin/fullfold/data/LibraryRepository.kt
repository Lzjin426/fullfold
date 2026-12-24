package com.lzjin.fullfold.data

import kotlinx.coroutines.flow.Flow

/**
 * 只读资料库数据入口（M1 / M2 共用契约）。
 *
 * 页面只依赖本接口的语义，不接触 assets、文件或网络细节：
 * - 元信息（库身份、各视图/文件夹/标签计数、缓存上限）以 [Flow] 暴露，后续远端实现可持续推送；
 * - 列表走确定性分页 [pageGallery] / [pageClips]，顺序固定、不随界面状态变化；
 * - 单条详情与搜索是挂起函数，便于后续换成异步请求；
 * - 搜索只覆盖已同步元数据（标题/标签/文件夹/来源/作者），不读取正文；
 * - 当前 [DemoLibraryRepository] 读取随包合成演示数据，不联网、不写入用户目录。
 */
interface LibraryRepository {

    /** 当前库的只读身份（演示值或真实远端提交）。 */
    val identity: LibraryIdentity

    /** 侧栏、筛选面板与设置页共用的只读元信息与计数。 */
    fun observeLibraryMeta(): Flow<LibraryMeta>

    /** 图库分页：筛选与排序在数据层完成，[offset] 为已跳过条数，[limit] 为本次页大小。 */
    suspend fun pageGallery(
        filter: GalleryFilter = GalleryFilter(),
        offset: Int = 0,
        limit: Int = DEFAULT_PAGE_SIZE,
    ): PagedResult<GalleryItem>

    /** 剪藏分页：按发布时间倒序（同日按 id 升序），筛选在数据层完成。 */
    suspend fun pageClips(
        filter: ClipFilter = ClipFilter(),
        offset: Int = 0,
        limit: Int = DEFAULT_PAGE_SIZE,
    ): PagedResult<ClipSummary>

    /** 单条图库详情；条目不存在时返回 null。 */
    suspend fun galleryItem(id: String): GalleryItem?

    /** 单篇剪藏正文与只读批注；不存在时返回 null。 */
    suspend fun clip(id: String): ClipArticle?

    /** 仅按已同步元数据检索（标题/标签/文件夹/来源/作者），不搜摘要与正文。 */
    suspend fun search(query: String, scope: SearchScope = SearchScope.ALL): SearchResults

    /** 预留的刷新入口；演示实现为空操作。 */
    suspend fun refresh()

    companion object {
        /** 默认页大小：保持演示库可观察的分页边界，同时避免首屏过碎。 */
        const val DEFAULT_PAGE_SIZE: Int = 6

        /** 单页上限，防止后续远端实现一次拉取过多。 */
        const val MAX_PAGE_SIZE: Int = 100
    }
}
