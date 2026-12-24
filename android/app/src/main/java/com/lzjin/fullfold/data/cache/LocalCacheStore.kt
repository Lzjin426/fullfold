package com.lzjin.fullfold.data.cache

import com.lzjin.fullfold.data.CacheState
import com.lzjin.fullfold.data.ItemStatus
import com.lzjin.fullfold.data.LibraryScope
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.MessageDigest
import java.util.Locale

/**
 * 本地分层缓存/索引骨架（纯 Kotlin，可 JVM 单测，不依赖 Android 框架）。
 *
 * 数据形态：
 * - L0 目录索引：内存 + 索引文件中的 `CATALOG` 段，记录轻量元数据；按编码后的索引行字节数计入 L0 小上限；
 * - L1/L2 对象：索引文件中的 `ENTRY` 段保存元信息，payload 存于 `objects/l1`、`objects/l2`（内存模式则保存在 Map）；
 * - 注入 [rootDir] 后，写索引用「临时文件 + 原子改名」，启动读回索引；索引损坏或缺失时安全重建为空（上层可重新播种），
 *   payload 缺失或哈希不符的条目被丢弃且不崩溃。
 *
 * 淘汰规则：
 * - 按 `(lastAccessMillis, accessSeq)` 认定为 LRU（[clock] 可注入，同毫秒用递增序号确定性排序）；
 * - `put` 时先淘汰同层最旧直到满足该层上限，再跨 L1/L2 淘汰最旧直到 L1+L2 ≤ 总上限；
 * - 单个对象超过所在层上限或总上限时直接拒绝（不驱逐其余条目）；
 * - 旧条目的 `generation` 与当前 catalog 世代不一致、或超过 TTL 策略时推导为 STALE。
 */
class LocalCacheStore(
    private val rootDir: File? = null,
    val policy: CacheBudgetPolicy = CacheBudgetPolicy(),
    private val clock: () -> Long = { System.currentTimeMillis() },
) {
    private val lock = Any()
    private val catalog = LinkedHashMap<String, CatalogRecord>()
    private val catalogLineSizes = HashMap<String, Long>()
    private var l0UsedBytes: Long = 0L
    private val entries = LinkedHashMap<CacheLayer, LinkedHashMap<String, CacheEntryMeta>>().apply {
        put(CacheLayer.L1_METADATA, LinkedHashMap())
        put(CacheLayer.L2_MEDIA, LinkedHashMap())
    }
    private val itemEntries = HashMap<String, LinkedHashSet<EntryRef>>()
    private val memoryPayloads = HashMap<String, ByteArray>()
    private var seqCounter: Long = 0L

    var generation: Long = DEFAULT_GENERATION
        private set

    /** 索引实际落盘次数（内存模式不落盘）；用于单测验证批量写入只持久化一次。 */
    internal var persistWrites: Int = 0
        private set

    init {
        require(rootDir == null || !rootDir.exists() || rootDir.isDirectory) { "rootDir must be a directory" }
        loadFromDisk()
    }

    // ---------- L0 目录索引 ----------

    fun upsertCatalogRecord(record: CatalogRecord): Unit = upsertCatalogRecords(listOf(record))

    /**
     * 批量写入 L0 目录记录：同一锁内逐条盖章写入（`lastAccessMillis`/`accessSeq` 与逐条
     * [upsertCatalogRecord] 等价），批末按 `l0MaxBytes` 做一次 LRU 淘汰并只落盘持久化一次。
     */
    fun upsertCatalogRecords(records: Collection<CatalogRecord>) = synchronized(lock) {
        if (records.isNotEmpty()) {
            var protectedId: String? = null
            for (record in records) {
                val stamped = record.copy(lastAccessMillis = clock(), accessSeq = nextSeq())
                putCatalogLocked(stamped)
                protectedId = stamped.itemId
            }
            evictCatalogToCapLocked(protectedId)
            persist()
        }
    }

    fun catalogRecord(itemId: String): CatalogRecord? = synchronized(lock) {
        val record = catalog[itemId] ?: return null
        touchCatalogLocked(itemId, record)
    }

    /**
     * 按轻量元数据查询 L0 目录（不读正文/媒体）：[text] 匹配标题/标签/文件夹/来源/作者（空白分词、全部命中）。
     */
    fun queryCatalog(
        text: String? = null,
        scope: LibraryScope? = null,
        status: ItemStatus? = null,
        folderId: String? = null,
        tag: String? = null,
    ): List<CatalogRecord> = synchronized(lock) {
        val tokens = text.orEmpty().trim().lowercase(Locale.ROOT).split(WHITESPACE).filter { it.isNotEmpty() }
        val matched = catalog.values.filter { record ->
            (scope == null || record.scope == scope) &&
                (status == null || record.status == status) &&
                (folderId == null || record.folderId == folderId) &&
                (tag == null || tag in record.tags) &&
                (tokens.isEmpty() || tokens.all { token -> token in searchTextOf(record) })
        }
        matched.map { record -> touchCatalogLocked(record.itemId, record) }
    }

    fun catalogRecords(): List<CatalogRecord> = synchronized(lock) { catalog.values.toList() }

    fun isCatalogEmpty(): Boolean = synchronized(lock) { catalog.isEmpty() }

    private fun touchCatalogLocked(itemId: String, record: CatalogRecord): CatalogRecord {
        val touched = record.copy(lastAccessMillis = clock(), accessSeq = nextSeq())
        catalog[itemId] = touched
        return touched
    }

    private fun searchTextOf(record: CatalogRecord): String = buildString {
        append(record.title).append(' ')
        append(record.tags.joinToString(" ")).append(' ')
        append(record.folderName).append(' ')
        append(record.source).append(' ')
        append(record.author)
    }.lowercase(Locale.ROOT)

    private fun l0UsedBytesLocked(): Long = l0UsedBytes

    private fun putCatalogLocked(record: CatalogRecord) {
        catalogLineSizes.remove(record.itemId)?.let { l0UsedBytes -= it }
        catalog.remove(record.itemId)
        val size = catalogLineSize(record)
        catalog[record.itemId] = record
        catalogLineSizes[record.itemId] = size
        l0UsedBytes += size
    }

    private fun removeCatalogLocked(itemId: String) {
        val size = catalogLineSizes.remove(itemId) ?: return
        catalog.remove(itemId)
        l0UsedBytes -= size
    }

    private fun clearCatalogLocked() {
        catalog.clear()
        catalogLineSizes.clear()
        l0UsedBytes = 0L
    }

    /** 按 `(lastAccessMillis, accessSeq)` 从最旧起淘汰，跳过 [protectedId]，直到满足 `l0MaxBytes` 或只剩 1 条。 */
    private fun evictCatalogToCapLocked(protectedId: String?) {
        if (l0UsedBytes <= policy.l0MaxBytes || catalog.size <= 1) return
        val victims = catalog.values
            .filter { it.itemId != protectedId }
            .sortedWith(compareBy<CatalogRecord> { it.lastAccessMillis }.thenBy { it.accessSeq })
        for (victim in victims) {
            if (l0UsedBytes <= policy.l0MaxBytes || catalog.size <= 1) break
            removeCatalogLocked(victim.itemId)
        }
    }

    // ---------- L1 / L2 对象缓存 ----------

    /** 写入 L1/L2 对象；超过层上限或总上限时返回 false 且不写入。 */
    fun put(
        layer: CacheLayer,
        key: String,
        itemId: String,
        bytes: ByteArray,
        contentType: String = "",
        generation: Long = this.generation,
    ): Boolean = synchronized(lock) {
        require(layer != CacheLayer.L0_CATALOG) { "L0 catalog is managed via upsertCatalogRecord" }
        val size = bytes.size.toLong()
        if (size > policy.maxBytesOf(layer) || size > policy.totalBytes) return false
        if (!writePayloadLocked(layer, key, bytes)) return false

        val now = clock()
        val map = layerMap(layer)
        map.remove(key)?.let(::unindexEntryLocked)
        val meta = CacheEntryMeta(
            key = key,
            layer = layer,
            itemId = itemId,
            bytes = size,
            sha256 = sha256Hex(bytes),
            contentType = contentType,
            lastAccessMillis = now,
            accessSeq = nextSeq(),
            generation = generation,
            validatedAtMillis = now,
        )
        map[key] = meta
        indexEntryLocked(meta)
        evictLayerLocked(layer, protectedKey = key)
        evictGlobalLocked(protectedKey = key)
        persist()
        true
    }

    /** 读取对象字节并刷新 LRU；payload 缺失或哈希不符时自愈移除该条目并返回 null。 */
    fun get(layer: CacheLayer, key: String): ByteArray? = synchronized(lock) {
        if (layer == CacheLayer.L0_CATALOG) return null
        val meta = layerMap(layer)[key] ?: return null
        val payload = readPayloadLocked(layer, key)
        if (payload == null || payload.size.toLong() != meta.bytes || sha256Hex(payload) != meta.sha256) {
            removeEntryLocked(meta, deletePayload = true)
            persist()
            return null
        }
        touchLocked(meta)
        payload
    }

    fun entryMeta(layer: CacheLayer, key: String): CacheEntryMeta? = synchronized(lock) {
        if (layer == CacheLayer.L0_CATALOG) null else layerMap(layer)[key]
    }

    fun entries(layer: CacheLayer): List<CacheEntryMeta> = synchronized(lock) {
        if (layer == CacheLayer.L0_CATALOG) emptyList() else layerMap(layer).values.toList()
    }

    fun touch(layer: CacheLayer, key: String): Boolean = synchronized(lock) {
        if (layer == CacheLayer.L0_CATALOG) return false
        val meta = layerMap(layer)[key] ?: return false
        touchLocked(meta)
        persist()
        true
    }

    /** 跨 L1/L2 按 key 刷新最近访问（key 在层内唯一）。 */
    fun touch(key: String): Boolean = synchronized(lock) {
        val meta = entries.values.firstNotNullOfOrNull { it[key] } ?: return false
        touchLocked(meta)
        persist()
        true
    }

    fun remove(layer: CacheLayer, key: String): Boolean = synchronized(lock) {
        if (layer == CacheLayer.L0_CATALOG) {
            val removed = key in catalog
            if (removed) removeCatalogLocked(key)
            if (removed) persist()
            return removed
        }
        val meta = layerMap(layer).remove(key) ?: return false
        unindexEntryLocked(meta)
        deletePayloadFile(layer, key)
        persist()
        true
    }

    fun clearLayer(layer: CacheLayer): Unit = synchronized(lock) {
        if (layer == CacheLayer.L0_CATALOG) {
            clearCatalogLocked()
        } else {
            layerMap(layer).values.toList().forEach { meta ->
                unindexEntryLocked(meta)
                deletePayloadFile(layer, meta.key)
            }
            layerMap(layer).clear()
        }
        persist()
    }

    /** 清理 L1 + L2，保留 L0 目录索引与 catalog 世代（清缓存后可立即恢复目录/状态推导）。 */
    fun clearMetadataAndMedia(): Unit = synchronized(lock) {
        listOf(CacheLayer.L1_METADATA, CacheLayer.L2_MEDIA).forEach { layer ->
            layerMap(layer).values.toList().forEach { meta ->
                unindexEntryLocked(meta)
                deletePayloadFile(layer, meta.key)
            }
            layerMap(layer).clear()
        }
        persist()
    }

    /** 模拟 M3 提交/catalog 世代更新：旧世代的 L1/L2 条目全部推导为 STALE。 */
    fun markCatalogGeneration(newGeneration: Long): Unit = synchronized(lock) {
        generation = newGeneration
        persist()
    }

    // ---------- 缓存状态推导 ----------

    fun stateOf(itemId: String): CacheState = synchronized(lock) { stateOfLocked(itemId) }

    fun statesFor(itemIds: List<String>): Map<String, CacheState> = synchronized(lock) {
        itemIds.associateWith { stateOfLocked(it) }
    }

    /** 按 `itemId → entries` 索引查询，避免每个条目都扫描全部 L1/L2 条目；每层取首个匹配以保持原判定语义。 */
    private fun stateOfLocked(itemId: String): CacheState {
        val refs = itemEntries[itemId] ?: return CacheState.UNCACHED
        var found = false
        for (layer in CACHE_LAYERS) {
            val ref = refs.firstOrNull { it.layer == layer } ?: continue
            val meta = layerMap(layer)[ref.key] ?: continue
            found = true
            if (isValidLocked(meta)) return CacheState.CACHED
        }
        return if (found) CacheState.STALE else CacheState.UNCACHED
    }

    private fun isValidLocked(meta: CacheEntryMeta): Boolean {
        if (meta.generation != generation) return false
        val ttl = policy.entryTtlMillis
        if (ttl > 0L && clock() - meta.validatedAtMillis > ttl) return false
        return true
    }

    // ---------- 统计 ----------

    fun stats(): CacheStats = synchronized(lock) {
        val l1 = layerMap(CacheLayer.L1_METADATA)
        val l2 = layerMap(CacheLayer.L2_MEDIA)
        val l1Used = l1.values.sumOf { it.bytes }
        val l2Used = l2.values.sumOf { it.bytes }
        val l0Used = l0UsedBytesLocked()
        var cached = 0
        var uncached = 0
        var stale = 0
        catalog.keys.forEach { id ->
            when (stateOfLocked(id)) {
                CacheState.CACHED -> cached++
                CacheState.UNCACHED -> uncached++
                CacheState.STALE -> stale++
            }
        }
        val layers = mapOf(
            CacheLayer.L0_CATALOG to LayerStats(CacheLayer.L0_CATALOG, l0Used, catalog.size, policy.l0MaxBytes),
            CacheLayer.L1_METADATA to LayerStats(CacheLayer.L1_METADATA, l1Used, l1.size, policy.l1MaxBytes),
            CacheLayer.L2_MEDIA to LayerStats(CacheLayer.L2_MEDIA, l2Used, l2.size, policy.l2MaxBytes),
        )
        CacheStats(
            layers = layers,
            l0UsedBytes = l0Used,
            l1UsedBytes = l1Used,
            l2UsedBytes = l2Used,
            totalUsedBytes = l1Used + l2Used,
            totalLimitBytes = policy.totalBytes,
            l0MaxBytes = policy.l0MaxBytes,
            l1MaxBytes = policy.l1MaxBytes,
            l2MaxBytes = policy.l2MaxBytes,
            catalogEntries = catalog.size,
            l1Entries = l1.size,
            l2Entries = l2.size,
            cachedCount = cached,
            uncachedCount = uncached,
            staleCount = stale,
            generation = generation,
        )
    }

    // ---------- 内部工具 ----------

    private fun layerMap(layer: CacheLayer): LinkedHashMap<String, CacheEntryMeta> =
        entries.getValue(layer)

    private fun nextSeq(): Long {
        seqCounter += 1L
        return seqCounter
    }

    private fun touchLocked(meta: CacheEntryMeta): CacheEntryMeta {
        val touched = meta.copy(lastAccessMillis = clock(), accessSeq = nextSeq())
        layerMap(meta.layer)[meta.key] = touched
        return touched
    }

    private fun evictLayerLocked(layer: CacheLayer, protectedKey: String) {
        val map = layerMap(layer)
        var used = map.values.sumOf { it.bytes }
        while (used > policy.maxBytesOf(layer) && map.size > 1) {
            val victim = map.values
                .filter { it.key != protectedKey }
                .minWithOrNull(lruOrder)
                ?: break
            removeEntryLocked(victim, deletePayload = true)
            used = map.values.sumOf { it.bytes }
        }
    }

    private fun evictGlobalLocked(protectedKey: String) {
        while (totalObjectsBytesLocked() > policy.totalBytes) {
            val victim = entries.values.asSequence()
                .flatMap { it.values.asSequence() }
                .filter { it.key != protectedKey }
                .minWithOrNull(lruOrder)
                ?: break
            removeEntryLocked(victim, deletePayload = true)
        }
    }

    private fun totalObjectsBytesLocked(): Long = entries.values.sumOf { map -> map.values.sumOf { it.bytes } }

    private fun removeEntryLocked(meta: CacheEntryMeta, deletePayload: Boolean) {
        val removed = layerMap(meta.layer).remove(meta.key) ?: return
        unindexEntryLocked(removed)
        if (deletePayload) deletePayloadFile(removed.layer, removed.key)
    }

    private fun indexEntryLocked(meta: CacheEntryMeta) {
        itemEntries.getOrPut(meta.itemId) { LinkedHashSet() }.add(EntryRef(meta.layer, meta.key))
    }

    private fun unindexEntryLocked(meta: CacheEntryMeta) {
        val refs = itemEntries[meta.itemId] ?: return
        refs.remove(EntryRef(meta.layer, meta.key))
        if (refs.isEmpty()) itemEntries.remove(meta.itemId)
    }

    private fun payloadFile(layer: CacheLayer, key: String): File {
        val root = requireNotNull(rootDir)
        val hash = sha256Hex(key.toByteArray(Charsets.UTF_8))
        return File(root, "objects/${layer.dirName()}/$hash.bin")
    }

    private fun writePayloadLocked(layer: CacheLayer, key: String, bytes: ByteArray): Boolean {
        if (rootDir == null) {
            memoryPayloads[memoryKey(layer, key)] = bytes.copyOf()
            return true
        }
        val target = payloadFile(layer, key)
        return try {
            target.parentFile?.mkdirs()
            val tmp = File(target.parentFile, "${target.name}.tmp")
            tmp.writeBytes(bytes)
            atomicMove(tmp, target)
            true
        } catch (_: Exception) {
            false
        }
    }

    private fun readPayloadLocked(layer: CacheLayer, key: String): ByteArray? {
        if (rootDir == null) return memoryPayloads[memoryKey(layer, key)]
        val file = payloadFile(layer, key)
        return try {
            if (file.isFile) file.readBytes() else null
        } catch (_: Exception) {
            null
        }
    }

    private fun deletePayloadFile(layer: CacheLayer, key: String) {
        if (rootDir == null) {
            memoryPayloads.remove(memoryKey(layer, key))
            return
        }
        runCatching { payloadFile(layer, key).delete() }
    }

    private fun memoryKey(layer: CacheLayer, key: String): String = "${layer.name}:$key"

    private fun persist() {
        val root = rootDir ?: return
        try {
            root.mkdirs()
            val tmp = File(root, INDEX_FILE + ".tmp")
            tmp.writeText(serializeIndexLocked(), Charsets.UTF_8)
            atomicMove(tmp, File(root, INDEX_FILE))
            persistWrites += 1
        } catch (_: Exception) {
            // 写索引失败不影响内存态；下次变更/重启按磁盘已有索引恢复。
        }
    }

    private fun serializeIndexLocked(): String = buildString {
        appendLine(INDEX_HEADER)
        appendLine("GEN\t$generation")
        appendLine("SEQ\t$seqCounter")
        appendLine("CATALOG\t${catalog.size}")
        catalog.values.forEach { appendLine(catalogLine(it)) }
        val allEntries = CacheLayer.entries.filter { it != CacheLayer.L0_CATALOG }.flatMap {
            layerMap(it).values
        }
        appendLine("ENTRY\t${allEntries.size}")
        allEntries.forEach { appendLine(entryLine(it)) }
    }

    private fun catalogLine(record: CatalogRecord): String = listOf(
        record.itemId,
        record.title,
        record.scope.name,
        record.kind,
        record.folderId,
        record.folderName,
        record.tags.joinToString(","),
        record.source,
        record.author,
        record.publishedAt,
        record.mediaBytes.toString(),
        record.status.name,
        record.lastAccessMillis.toString(),
        record.accessSeq.toString(),
    ).joinToString("\t") { encodeField(it) }

    private fun entryLine(meta: CacheEntryMeta): String = listOf(
        meta.layer.name,
        meta.key,
        meta.itemId,
        meta.bytes.toString(),
        meta.sha256,
        meta.contentType,
        meta.lastAccessMillis.toString(),
        meta.accessSeq.toString(),
        meta.generation.toString(),
        meta.validatedAtMillis.toString(),
    ).joinToString("\t") { encodeField(it) }

    private fun catalogLineSize(record: CatalogRecord): Long =
        (catalogLine(record).length + 1).toLong() * 1L // 以编码后 ASCII 字符计（编码结果全为 ASCII）

    private fun loadFromDisk() {
        val root = rootDir ?: return
        val indexFile = File(root, INDEX_FILE)
        if (!indexFile.isFile) return
        try {
            parseIndex(indexFile.readLines(Charsets.UTF_8))
            dropEntriesWithMissingPayload()
        } catch (_: Exception) {
            resetInMemory()
            runCatching { File(root, "objects").deleteRecursively() }
        }
    }

    private fun resetInMemory() {
        clearCatalogLocked()
        entries.values.forEach { it.clear() }
        itemEntries.clear()
        memoryPayloads.clear()
        seqCounter = 0L
        generation = DEFAULT_GENERATION
    }

    private fun parseIndex(lines: List<String>) {
        var cursor = 0
        fun next(): String {
            require(cursor < lines.size) { "unexpected EOF" }
            return lines[cursor++]
        }
        require(next() == INDEX_HEADER) { "bad header" }
        val genLine = next().split("\t")
        require(genLine.size == 2 && genLine[0] == "GEN") { "bad GEN" }
        val loadedGeneration = genLine[1].toLong()
        val seqLine = next().split("\t")
        require(seqLine.size == 2 && seqLine[0] == "SEQ") { "bad SEQ" }
        var maxSeq = seqLine[1].toLong()
        val catalogCountLine = next().split("\t")
        require(catalogCountLine.size == 2 && catalogCountLine[0] == "CATALOG") { "bad CATALOG" }
        val catalogCount = catalogCountLine[1].toInt()
        require(catalogCount >= 0) { "negative catalog count" }

        val loadedCatalog = LinkedHashMap<String, CatalogRecord>()
        repeat(catalogCount) {
            val fields = next().split("\t").map(::decodeField)
            require(fields.size == 14) { "bad catalog record" }
            val tags = fields[6].let { if (it.isEmpty()) emptyList() else it.split(",") }
            val record = CatalogRecord(
                itemId = fields[0],
                title = fields[1],
                scope = LibraryScope.valueOf(fields[2]),
                kind = fields[3],
                folderId = fields[4],
                folderName = fields[5],
                tags = tags,
                source = fields[7],
                author = fields[8],
                publishedAt = fields[9],
                mediaBytes = fields[10].toLong(),
                status = ItemStatus.valueOf(fields[11]),
                lastAccessMillis = fields[12].toLong(),
                accessSeq = fields[13].toLong(),
            )
            maxSeq = maxOf(maxSeq, record.accessSeq)
            loadedCatalog[record.itemId] = record
        }

        val entryCountLine = next().split("\t")
        require(entryCountLine.size == 2 && entryCountLine[0] == "ENTRY") { "bad ENTRY" }
        val entryCount = entryCountLine[1].toInt()
        require(entryCount >= 0) { "negative entry count" }
        val loadedEntries = HashMap<CacheLayer, LinkedHashMap<String, CacheEntryMeta>>().apply {
            put(CacheLayer.L1_METADATA, LinkedHashMap())
            put(CacheLayer.L2_MEDIA, LinkedHashMap())
        }
        repeat(entryCount) {
            val fields = next().split("\t").map(::decodeField)
            require(fields.size == 10) { "bad entry record" }
            val layer = CacheLayer.valueOf(fields[0])
            require(layer != CacheLayer.L0_CATALOG) { "L0 entry not allowed" }
            val meta = CacheEntryMeta(
                layer = layer,
                key = fields[1],
                itemId = fields[2],
                bytes = fields[3].toLong(),
                sha256 = fields[4],
                contentType = fields[5],
                lastAccessMillis = fields[6].toLong(),
                accessSeq = fields[7].toLong(),
                generation = fields[8].toLong(),
                validatedAtMillis = fields[9].toLong(),
            )
            maxSeq = maxOf(maxSeq, meta.accessSeq)
            loadedEntries.getValue(layer)[meta.key] = meta
        }
        require(cursor == lines.size || lines.drop(cursor).all { it.isEmpty() })

        clearCatalogLocked()
        loadedCatalog.values.forEach { record ->
            val size = catalogLineSize(record)
            catalog[record.itemId] = record
            catalogLineSizes[record.itemId] = size
            l0UsedBytes += size
        }
        entries.clear()
        entries.putAll(loadedEntries)
        itemEntries.clear()
        entries.values.forEach { map -> map.values.forEach(::indexEntryLocked) }
        seqCounter = maxSeq
        generation = loadedGeneration
    }

    private fun dropEntriesWithMissingPayload() {
        if (rootDir == null) return
        var changed = false
        entries.forEach { (layer, map) ->
            val invalid = map.values.filter { meta ->
                val file = payloadFile(layer, meta.key)
                !file.isFile || file.length() != meta.bytes
            }
            invalid.forEach { meta ->
                map.remove(meta.key)
                unindexEntryLocked(meta)
                deletePayloadFile(layer, meta.key)
                changed = true
            }
        }
        if (changed) persist()
    }

    private fun atomicMove(tmp: File, target: File) {
        try {
            Files.move(
                tmp.toPath(),
                target.toPath(),
                StandardCopyOption.REPLACE_EXISTING,
                StandardCopyOption.ATOMIC_MOVE,
            )
        } catch (_: AtomicMoveNotSupportedException) {
            Files.move(tmp.toPath(), target.toPath(), StandardCopyOption.REPLACE_EXISTING)
        }
    }

    private fun CacheLayer.dirName(): String = name.lowercase(Locale.ROOT)

    private data class EntryRef(val layer: CacheLayer, val key: String)

    companion object {
        const val INDEX_FILE = "cache-index.txt"
        const val INDEX_HEADER = "FULLFOLD_CACHE_V1"
        const val DEFAULT_GENERATION = 1L
        private val WHITESPACE = Regex("\\s+")
        private val LRU_ORDER: Comparator<CacheEntryMeta> =
            compareBy<CacheEntryMeta> { it.lastAccessMillis }.thenBy { it.accessSeq }
        private val lruOrder: Comparator<CacheEntryMeta> = LRU_ORDER
        private val HEX = "0123456789ABCDEF".toCharArray()
        private val CACHE_LAYERS: List<CacheLayer> = listOf(CacheLayer.L1_METADATA, CacheLayer.L2_MEDIA)

        fun sha256Hex(bytes: ByteArray): String {
            val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
            return buildString(digest.size * 2) {
                digest.forEach { b ->
                    val v = b.toInt() and 0xFF
                    append(HEX[v shr 4])
                    append(HEX[v and 0x0F])
                }
            }
        }

        internal fun encodeField(value: String): String {
            val bytes = value.toByteArray(Charsets.UTF_8)
            val sb = StringBuilder(bytes.size)
            for (byte in bytes) {
                val c = byte.toInt() and 0xFF
                if (c < 0x20 || c > 0x7E || c == '%'.code || c == '\t'.code) {
                    sb.append('%').append(HEX[c shr 4]).append(HEX[c and 0x0F])
                } else {
                    sb.append(c.toChar())
                }
            }
            return sb.toString()
        }

        internal fun decodeField(value: String): String {
            if ('%' !in value) return value
            val out = ByteArrayOutputStream(value.length)
            var i = 0
            while (i < value.length) {
                val ch = value[i]
                if (ch == '%') {
                    require(i + 2 < value.length) { "truncated escape" }
                    out.write(value.substring(i + 1, i + 3).toInt(16))
                    i += 3
                } else {
                    out.write(ch.code)
                    i += 1
                }
            }
            return out.toString(Charsets.UTF_8.name())
        }
    }
}
