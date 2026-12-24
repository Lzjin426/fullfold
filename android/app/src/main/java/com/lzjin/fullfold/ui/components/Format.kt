package com.lzjin.fullfold.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import com.lzjin.fullfold.R
import java.util.Locale

/** 视频时长：0:42 / 1:18。 */
fun formatDuration(totalSeconds: Int): String {
    val safe = totalSeconds.coerceAtLeast(0)
    val hours = safe / 3600
    val minutes = (safe % 3600) / 60
    val seconds = safe % 60
    return if (hours > 0) {
        String.format(Locale.US, "%d:%02d:%02d", hours, minutes, seconds)
    } else {
        String.format(Locale.US, "%d:%02d", minutes, seconds)
    }
}

/** 十进制文件体积展示：2.8 MB / 58 KB（与展示素材体积口径一致）。 */
fun formatBytes(bytes: Long): String {
    val safe = bytes.coerceAtLeast(0)
    return when {
        safe >= 1_000_000_000L -> String.format(Locale.US, "%.1f GB", safe / 1_000_000_000.0)
        safe >= 1_000_000L -> String.format(Locale.US, "%.1f MB", safe / 1_000_000.0)
        safe >= 1_000L -> String.format(Locale.US, "%.0f KB", safe / 1_000.0)
        else -> "$safe B"
    }
}

/** ISO 日期 2026-11-18 转为本地化日期文案；无法解析时原样显示。 */
@Composable
fun formatDate(isoDate: String): String {
    val parts = isoDate.split("-")
    val year = parts.getOrNull(0)?.toIntOrNull()
    val month = parts.getOrNull(1)?.toIntOrNull()
    val day = parts.getOrNull(2)?.toIntOrNull()
    return if (year != null && month != null && day != null) {
        stringResource(R.string.date_format, year, month, day)
    } else {
        isoDate
    }
}
