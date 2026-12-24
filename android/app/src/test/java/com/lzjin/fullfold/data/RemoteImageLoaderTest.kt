package com.lzjin.fullfold.data

import org.junit.Assert.assertEquals
import org.junit.Test

class RemoteImageLoaderTest {

    @Test
    fun sampleSizeStaysOneWhenWithinLimit() {
        assertEquals(1, remoteSampleSize(480, 480, 480))
        assertEquals(1, remoteSampleSize(256, 192, 480))
        assertEquals(1, remoteSampleSize(480, 100, 480))
        assertEquals(1, remoteSampleSize(0, 0, 480))
        assertEquals(1, remoteSampleSize(-10, 50, 480))
    }

    @Test
    fun sampleSizeHalvesByPowerOfTwoUntilWithinLongestSideLimit() {
        assertEquals(2, remoteSampleSize(481, 100, 480))
        assertEquals(2, remoteSampleSize(960, 480, 480))
        assertEquals(4, remoteSampleSize(1000, 500, 480))
        assertEquals(4, remoteSampleSize(1920, 1080, 480))
        assertEquals(16, remoteSampleSize(4000, 3000, 480))
        assertEquals(2, remoteSampleSize(360, 720, 360))
    }

    @Test
    fun sampleSizeRespectsTinyAndInvalidCaps() {
        // cap 下限按 1 处理：整数除法下取到最长边 ≤ cap 的最小幂次样本（与 DemoImageLoader 口径一致）。
        assertEquals(256, remoteSampleSize(500, 100, 0))
        assertEquals(256, remoteSampleSize(500, 100, -1))
        assertEquals(512, remoteSampleSize(1000, 100, 1))
        assertEquals(1, remoteSampleSize(1, 1, 1))
    }
}
