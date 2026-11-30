package com.printninja.android_print

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PdfGeometryTest {
    @Test
    fun a4LaysOutAtTheWebsCssPixelWidth() {
        val g = pdfGeometry(210.0, 297.0)
        // 210 mm × 96 / 25.4 = 793.7 CSS px, the width every browser gives A4.
        assertEquals(794, g.viewWidthPx)
        assertEquals(1122.52, g.pageHeightCssPx, 0.01)
        // 595 × 842 pt is the PDF world's A4.
        assertEquals(595, g.pageWidthPt)
        assertEquals(842, g.pageHeightPt)
    }

    @Test
    fun theViewWidthDoesNotDependOnTheScreen() {
        // The geometry takes no density at all: a 420 dpi phone and a 160 dpi
        // tablet lay the same sheet out identically (it used to scale with it).
        assertEquals(pdfGeometry(100.0, 150.0), pdfGeometry(100.0, 150.0))
        assertEquals(378, pdfGeometry(100.0, 150.0).viewWidthPx)
    }

    @Test
    fun aLandscapeSheetStaysAsGiven() {
        // Rust hands over the sheet already oriented (297 × 210): no swap here.
        val g = pdfGeometry(297.0, 210.0)
        assertTrue(g.viewWidthPx > g.pageHeightCssPx)
        assertTrue(g.pageWidthPt > g.pageHeightPt)
    }

    @Test
    fun degenerateSizesStillMakeAPage() {
        val g = pdfGeometry(0.0, 0.0)
        assertEquals(1, g.viewWidthPx)
        assertEquals(1, g.pageWidthPt)
        assertEquals(1, g.pageHeightPt)
        assertEquals(1.0, g.pageHeightCssPx, 0.0)
    }

    @Test
    fun oneSheetIsOnePageEvenWhenTheViewRoundsUp() {
        val page = pdfGeometry(210.0, 297.0).pageHeightCssPx
        // The view measures A4 as 1123 px: the fraction must not add a page.
        assertEquals(1, pdfPageCount(1123, page))
        assertEquals(1, pdfPageCount(1122, page))
    }

    @Test
    fun severalSheetsAreSeveralPages() {
        val page = pdfGeometry(210.0, 297.0).pageHeightCssPx
        assertEquals(2, pdfPageCount(2245, page))
        assertEquals(3, pdfPageCount(3368, page))
    }

    @Test
    fun anEmptyViewStillPrintsOnePage() {
        val page = pdfGeometry(100.0, 150.0).pageHeightCssPx
        assertEquals(1, pdfPageCount(0, page))
        assertEquals(1, pdfPageCount(1, page))
    }

    @Test
    fun paginationSettlesOnTwoEqualLoadedPolls() {
        assertTrue(paginationSettled(3, 3))
        assertTrue(paginationSettled(0, 0))
    }

    @Test
    fun paginationIsNotSettledWhileFramesLoadOrCountChanges() {
        assertTrue(!paginationSettled(-2, 3))
        assertTrue(!paginationSettled(3, 5))
        assertTrue(!paginationSettled(3, -1))
        assertTrue(!paginationSettled(-1, -1))
    }
}
