package com.lzjin.fullfold.ui.components

import org.junit.Assert.assertEquals
import org.junit.Test

class GalleryAspectRatioTest {

    @Test
    fun zeroOrNegativeDimensionsFallBackToSquare() {
        assertEquals(1f, galleryAspectRatio(0, 0), 0f)
        assertEquals(1f, galleryAspectRatio(0, 192), 0f)
        assertEquals(1f, galleryAspectRatio(256, 0), 0f)
        assertEquals(1f, galleryAspectRatio(-1, 192), 0f)
        assertEquals(1f, galleryAspectRatio(256, -1), 0f)
        assertEquals(1f, galleryAspectRatio(Int.MIN_VALUE, Int.MIN_VALUE), 0f)
    }

    @Test
    fun normalDimensionsKeepWidthOverHeightRatio() {
        assertEquals(4f / 3f, galleryAspectRatio(256, 192), 0.0001f)
        assertEquals(1f, galleryAspectRatio(100, 100), 0f)
        assertEquals(0.75f, galleryAspectRatio(192, 256), 0.0001f)
        // 与修复前 height/width 夹紧 [0.72, 1.38] 等价：1/0.75 = 1.3333。
        assertEquals(1f / 0.75f, galleryAspectRatio(300, 225), 0.0001f)
    }

    @Test
    fun extremeDimensionsAreClampedToSafeRange() {
        val maxRatio = 1f / 0.72f
        val minRatio = 1f / 1.38f
        assertEquals(maxRatio, galleryAspectRatio(Int.MAX_VALUE, 1), 0.0001f)
        assertEquals(maxRatio, galleryAspectRatio(4000, 100), 0.0001f)
        assertEquals(minRatio, galleryAspectRatio(1, Int.MAX_VALUE), 0.0001f)
        assertEquals(minRatio, galleryAspectRatio(100, 4000), 0.0001f)
    }

    @Test
    fun tileGuardRejectsNonFiniteAndNonPositiveAspectRatios() {
        assertEquals(1f, safeGalleryAspectRatio(Float.NaN), 0f)
        assertEquals(1f, safeGalleryAspectRatio(Float.POSITIVE_INFINITY), 0f)
        assertEquals(1f, safeGalleryAspectRatio(Float.NEGATIVE_INFINITY), 0f)
        assertEquals(1f, safeGalleryAspectRatio(0f), 0f)
        assertEquals(1f, safeGalleryAspectRatio(-0.5f), 0f)
        assertEquals(1.25f, safeGalleryAspectRatio(1.25f), 0f)
    }
}
