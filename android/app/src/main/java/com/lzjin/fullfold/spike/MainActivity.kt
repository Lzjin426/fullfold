package com.lzjin.fullfold.spike

import android.graphics.BitmapFactory
import android.os.Bundle
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.fullfold_android_ffi.CatalogPage
import uniffi.fullfold_android_ffi.FfiException
import uniffi.fullfold_android_ffi.ItemSummary
import uniffi.fullfold_android_ffi.MediaFile
import uniffi.fullfold_android_ffi.ReadConfig
import uniffi.fullfold_android_ffi.ReadSession
import java.io.File
import java.util.concurrent.atomic.AtomicInteger

private val Accent = Color(0xFF2F7CF6)
private val Ink = Color(0xFF141416)
private val Muted = Color(0xFF6B6F76)
private val SurfaceBg = Color(0xFFF4F4F6)
private val OkGreen = Color(0xFF1E8E3E)
private val ErrRed = Color(0xFFC5221F)
private const val BASE_URL = "http://10.0.2.2:8787"

private data class UiState(
    val busy: Boolean = false,
    val page: CatalogPage? = null,
    val selectedItem: ItemSummary? = null,
    val media: MediaFile? = null,
    val bitmap: ImageBitmap? = null,
    val error: String? = null,
    val notice: String? = null,
    val log: List<String> = emptyList(),
)

class MainActivity : ComponentActivity() {
    private var state by mutableStateOf(UiState())
    private val generation = AtomicInteger(0)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val startedAt = SystemClock.elapsedRealtime()
    private var session: ReadSession? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            MaterialTheme(colorScheme = lightColorScheme(primary = Accent)) {
                SpikeScreen(
                    state = state,
                    onRead = ::readCatalog,
                    onCancelTest = ::runCancelTest,
                    onTimeoutTest = ::runTimeoutTest,
                    onOpenMedia = ::openMedia,
                    onClearLog = { state = state.copy(log = emptyList()) },
                )
            }
        }
    }

    override fun onDestroy() {
        session?.cancel()
        session = null
        scope.cancel()
        super.onDestroy()
    }

    private fun log(line: String) {
        val stamp = SystemClock.elapsedRealtime() - startedAt
        state = state.copy(log = (state.log + "+${stamp}ms $line").takeLast(40))
    }

    private fun fail(gen: Int, label: String, error: Throwable) {
        if (generation.get() != gen) {
            log("丢弃过期任务的失败结果：$label")
            return
        }
        val mapped = when (error) {
            is FfiException.Cancelled -> "Cancelled（已取消）"
            is FfiException.TimedOut -> "TimedOut（超时）"
            is FfiException.InvalidConfig -> "InvalidConfig：${error.detail}"
            is FfiException.Network -> "Network：${error.detail}"
            is FfiException.Protocol -> "Protocol：${error.detail}"
            is FfiException.NotFound -> "NotFound：${error.detail}"
            is FfiException.Io -> "Io：${error.detail}"
            else -> "${error::class.simpleName}: ${error.message}"
        }
        state = state.copy(busy = false, error = mapped)
        log("$label：$mapped")
    }

    private fun readCatalog() {
        val gen = generation.incrementAndGet()
        session?.cancel()
        session = null
        scope.launch {
            state = state.copy(busy = true, error = null, notice = null, media = null, bitmap = null, selectedItem = null)
            log("读取目录：head.json → commit → tree → item.json（prefix=sync, timeout=4000ms）")
            val started = SystemClock.elapsedRealtime()
            val result = runCatching {
                withContext(Dispatchers.IO) {
                    val created = ReadSession(ReadConfig(BASE_URL, "sync", 4000u))
                    created to created.fetchCatalog(0u, 8u)
                }
            }
            if (generation.get() != gen) {
                log("丢弃过期任务的目录结果")
                return@launch
            }
            result.onSuccess { (created, page) ->
                session = created
                val ms = SystemClock.elapsedRealtime() - started
                state = state.copy(busy = false, page = page)
                log(
                    "目录成功：${page.items.size} 条 / itemsTotal=${page.itemsTotal} / entries=${page.entriesTotal}，" +
                        "请求=${page.requests}，耗时=${ms}ms（Rust 侧 ${page.elapsedMs}ms）",
                )
            }.onFailure { error -> fail(gen, "目录读取失败", error) }
        }
    }

    private fun openMedia(item: ItemSummary) {
        val gen = generation.incrementAndGet()
        scope.launch {
            state = state.copy(busy = true, error = null, notice = null, selectedItem = item, media = null, bitmap = null)
            val dest = File(filesDir, "media").absolutePath
            log("打开媒体：fetchMedia(${item.id}) → $dest")
            val started = SystemClock.elapsedRealtime()
            val result = runCatching {
                withContext(Dispatchers.IO) {
                    val active = session ?: ReadSession(ReadConfig(BASE_URL, "sync", 4000u)).also { session = it }
                    val file = active.fetchMedia(item.id, dest)
                    val decoded = BitmapFactory.decodeFile(file.path)?.asImageBitmap()
                    file to decoded
                }
            }
            if (generation.get() != gen) {
                log("丢弃过期任务的媒体结果")
                return@launch
            }
            result.onSuccess { (file, decoded) ->
                val ms = SystemClock.elapsedRealtime() - started
                state = state.copy(busy = false, media = file, bitmap = decoded)
                log(
                    "媒体已校验落盘：${file.bytes} 字节，${file.mime}，sha=${file.sha256.take(12)}…，" +
                        "请求=${file.requests}，耗时=${ms}ms，解码=${if (decoded != null) "成功" else "失败"}",
                )
            }.onFailure { error -> fail(gen, "媒体读取失败", error) }
        }
    }

    private fun runCancelTest() {
        val gen = generation.incrementAndGet()
        session?.cancel()
        session = null
        scope.launch {
            state = state.copy(busy = true, error = null, notice = null)
            log("取消测试：prefix=slow（服务端延迟 1200ms），150ms 后调用 cancel()")
            val started = SystemClock.elapsedRealtime()
            val created = withContext(Dispatchers.IO) { ReadSession(ReadConfig(BASE_URL, "slow", 4000u)) }
            val job = launch(Dispatchers.IO) {
                val outcome = runCatching { created.fetchCatalog(0u, 8u) }
                val elapsed = SystemClock.elapsedRealtime() - started
                withContext(Dispatchers.Main.immediate) {
                    if (generation.get() != gen) {
                        log("丢弃过期任务的取消测试结果")
                        return@withContext
                    }
                    val error = outcome.exceptionOrNull()
                    if (error is FfiException.Cancelled) {
                        val text = getString(R.string.cancel_verified, elapsed)
                        state = state.copy(busy = false, error = null, notice = text)
                        log(text)
                    } else {
                        fail(gen, "取消验证失败（期望 Cancelled）", error ?: IllegalStateException("意外成功"))
                    }
                }
            }
            delay(150)
            created.cancel()
            log("已调用 ReadSession.cancel()（+150ms）")
            job.join()
        }
    }

    private fun runTimeoutTest() {
        val gen = generation.incrementAndGet()
        scope.launch {
            state = state.copy(busy = true, error = null, notice = null)
            log("超时测试：prefix=stall（服务端延迟 2500ms），timeout_ms=600")
            val started = SystemClock.elapsedRealtime()
            val error = runCatching {
                withContext(Dispatchers.IO) {
                    val created = ReadSession(ReadConfig(BASE_URL, "stall", 600u))
                    created.fetchCatalog(0u, 8u)
                }
            }.exceptionOrNull()
            val elapsed = SystemClock.elapsedRealtime() - started
            if (generation.get() != gen) {
                log("丢弃过期任务的超时测试结果")
                return@launch
            }
            if (error is FfiException.TimedOut) {
                val text = getString(R.string.timeout_verified, elapsed)
                state = state.copy(busy = false, error = null, notice = text)
                log(text)
            } else {
                fail(gen, "超时验证失败（期望 TimedOut）", error ?: IllegalStateException("意外成功"))
            }
        }
    }
}

@Composable
private fun SpikeScreen(
    state: UiState,
    onRead: () -> Unit,
    onCancelTest: () -> Unit,
    onTimeoutTest: () -> Unit,
    onOpenMedia: (ItemSummary) -> Unit,
    onClearLog: () -> Unit,
) {
    Surface(modifier = Modifier.fillMaxSize(), color = Color.White) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .systemBarsPadding()
                .padding(horizontal = 16.dp, vertical = 12.dp),
        ) {
            Text("Fullfold FFI Spike", fontSize = 22.sp, fontWeight = FontWeight.Bold, color = Ink)
            Text(
                "Rust fullfold-core 协议只读链路 · UniFFI → Kotlin/Compose · $BASE_URL",
                fontSize = 12.sp,
                color = Muted,
            )
            Spacer(Modifier.height(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Button(
                    onClick = onRead,
                    enabled = !state.busy,
                    colors = ButtonDefaults.buttonColors(containerColor = Accent),
                ) { Text("读取目录") }
                OutlinedButton(onClick = onCancelTest, enabled = !state.busy) { Text("取消测试") }
                OutlinedButton(onClick = onTimeoutTest, enabled = !state.busy) { Text("超时测试") }
            }
            Spacer(Modifier.height(8.dp))
            if (state.busy) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(
                        Modifier
                            .size(8.dp)
                            .clip(RoundedCornerShape(4.dp))
                            .background(Accent),
                    )
                    Spacer(Modifier.width(6.dp))
                    Text("后台线程执行中（Rust 阻塞调用，不占主线程）…", fontSize = 12.sp, color = Accent)
                }
            }
            state.error?.let { message ->
                Text("错误：$message", fontSize = 13.sp, color = ErrRed, fontWeight = FontWeight.Medium)
            }
            state.notice?.let { message ->
                Text(message, fontSize = 13.sp, color = OkGreen, fontWeight = FontWeight.Medium)
            }
            Spacer(Modifier.height(6.dp))

            Column(
                modifier = Modifier
                    .weight(1f)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                state.page?.let { page -> CatalogSummaryCard(page) }
                state.page?.items?.forEach { item ->
                    ItemCard(item = item, selected = state.selectedItem?.id == item.id, onOpen = { onOpenMedia(item) })
                }
                state.media?.let { media -> MediaCard(media = media, bitmap = state.bitmap) }
                LogCard(state.log, onClearLog)
            }
        }
    }
}

@Composable
private fun CatalogSummaryCard(page: CatalogPage) {
    Card(colors = CardDefaults.cardColors(containerColor = SurfaceBg)) {
        Column(Modifier.fillMaxWidth().padding(12.dp)) {
            Text("已校验提交（一次读取绑定）", fontWeight = FontWeight.SemiBold, fontSize = 13.sp, color = Ink)
            Spacer(Modifier.height(4.dp))
            MonoLine("head.seq=${page.head.seq} · head_id=${page.head.headId}")
            MonoLine("commit=${page.commitSha.take(16)}…")
            MonoLine("tree=${page.treeSha.take(16)}…")
            MonoLine("entries=${page.entriesTotal} · items=${page.itemsTotal} · page=${page.items.size}（offset=${page.offset}, size=${page.pageSize}）")
            MonoLine("requests=${page.requests} · elapsed=${page.elapsedMs}ms")
            Text(stringResource(R.string.catalog_verify_note), fontSize = 11.sp, color = OkGreen)
        }
    }
}

@Composable
private fun ItemCard(item: ItemSummary, selected: Boolean, onOpen: () -> Unit) {
    Card(
        modifier = Modifier
            .fillMaxWidth()
            .border(1.dp, if (selected) Accent else Color(0xFFE3E5E8), RoundedCornerShape(12.dp))
            .clickable(onClick = onOpen),
        colors = CardDefaults.cardColors(containerColor = Color.White),
    ) {
        Column(Modifier.fillMaxWidth().padding(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    item.title,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = Ink,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Spacer(Modifier.width(8.dp))
                Text(
                    "已校验 ✓",
                    fontSize = 11.sp,
                    color = OkGreen,
                    fontWeight = FontWeight.Medium,
                )
            }
            Spacer(Modifier.height(4.dp))
            MonoLine("id=${item.id} · kind=${item.kind} · ${item.itemBytes}B")
            MonoLine("path=${item.itemPath}")
            MonoLine("item.json sha=${item.itemSha256.take(16)}…")
            item.sourceUrl?.let { MonoLine("source=$it") }
            Spacer(Modifier.height(6.dp))
            Text("点按：经 FFI 校验并落盘原始媒体 → 显示图片", fontSize = 11.sp, color = Accent)
        }
    }
}

@Composable
private fun MediaCard(media: MediaFile, bitmap: ImageBitmap?) {
    Card(colors = CardDefaults.cardColors(containerColor = SurfaceBg)) {
        Column(Modifier.fillMaxWidth().padding(12.dp)) {
            Text("媒体已落盘并校验", fontWeight = FontWeight.SemiBold, fontSize = 13.sp, color = Ink)
            Spacer(Modifier.height(8.dp))
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(180.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(Color.White)
                    .border(1.dp, Color(0xFFE3E5E8), RoundedCornerShape(10.dp)),
                contentAlignment = Alignment.Center,
            ) {
                if (bitmap != null) {
                    Image(
                        bitmap = bitmap,
                        contentDescription = "从测试服务读取并校验落盘的图片",
                        contentScale = ContentScale.Fit,
                        modifier = Modifier.fillMaxSize().padding(8.dp),
                    )
                } else {
                    Text("BitmapFactory 解码失败", color = ErrRed, fontSize = 12.sp)
                }
            }
            Spacer(Modifier.height(6.dp))
            MonoLine("item=${media.itemId} · ${media.bytes}B · ${media.mime}")
            MonoLine("sha256=${media.sha256.take(24)}…（${if (media.verified) "校验通过 ✓" else "未校验"}）")
            MonoLine("file=${media.path}")
            MonoLine("requests=${media.requests} · elapsed=${media.elapsedMs}ms")
        }
    }
}

@Composable
private fun LogCard(log: List<String>, onClear: () -> Unit) {
    Card(colors = CardDefaults.cardColors(containerColor = Color(0xFF0D1B3E))) {
        Column(Modifier.fillMaxWidth().padding(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("运行日志（Rust FFI 实测）", color = Color(0xFFD6E2FF), fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                Text(
                    "清空",
                    color = Color(0xFF8FB6FF),
                    fontSize = 11.sp,
                    modifier = Modifier.clickable(onClick = onClear),
                )
            }
            Spacer(Modifier.height(6.dp))
            Column(
                modifier = Modifier.heightIn(max = 220.dp).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                if (log.isEmpty()) {
                    Text("尚无日志", color = Color(0xFF8FA3C8), fontSize = 11.sp, fontFamily = FontFamily.Monospace)
                }
                log.forEach { line ->
                    Text(line, color = Color(0xFFE8F0FF), fontSize = 11.sp, fontFamily = FontFamily.Monospace)
                }
            }
        }
    }
}

@Composable
private fun MonoLine(text: String) {
    Text(text, fontSize = 11.sp, color = Muted, fontFamily = FontFamily.Monospace)
}
