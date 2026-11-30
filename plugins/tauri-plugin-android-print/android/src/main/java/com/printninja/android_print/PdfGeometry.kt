package com.printninja.android_print

import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.roundToInt

/** CSS pixels per millimetre: the web's fixed 96 px per inch. */
internal const val CSS_PX_PER_MM = 96.0 / 25.4

/** PDF points per CSS pixel: 72 pt per inch over 96 px per inch. */
internal const val PT_PER_CSS_PX = 72.0 / 96.0

/** PDF points per millimetre: 72 pt per inch over 25.4 mm per inch. */
private const val PT_PER_MM = 72.0 / 25.4

/**
 * How one sheet maps onto a PDF page.
 *
 * The print layout is written in physical units (`.pn-sheet` is `Wmm` ×
 * `Hmm`), and a CSS millimetre is 96 / 25.4 CSS px. The WebView therefore
 * has to be laid out at exactly that many CSS px, and — because the view is
 * created from a 160 dpi context (see `cssPixelContext`) — 1 CSS px is 1
 * device px, so [viewWidthPx] is both. Sizing it from the screen's real
 * density instead (what this code used to do) lays the sheet out about 1.67×
 * too wide at 420 dpi, and every document came out at 60 % scale.
 *
 * @property viewWidthPx the WebView's width, in CSS px = device px.
 * @property pageHeightCssPx one page's height in CSS px, **not rounded**:
 *   a rounded height drifts by up to half a pixel per page.
 * @property pageWidthPt the PDF page width in points.
 * @property pageHeightPt the PDF page height in points.
 */
internal data class PdfGeometry(
    val viewWidthPx: Int,
    val pageHeightCssPx: Double,
    val pageWidthPt: Int,
    val pageHeightPt: Int,
)

/** The page mapping for a [widthMm] × [heightMm] sheet. */
internal fun pdfGeometry(widthMm: Double, heightMm: Double): PdfGeometry =
    PdfGeometry(
        viewWidthPx = (widthMm * CSS_PX_PER_MM).roundToInt().coerceAtLeast(1),
        pageHeightCssPx = (heightMm * CSS_PX_PER_MM).coerceAtLeast(1.0),
        pageWidthPt = (widthMm * PT_PER_MM).roundToInt().coerceAtLeast(1),
        pageHeightPt = (heightMm * PT_PER_MM).roundToInt().coerceAtLeast(1),
    )

/**
 * How many pages a laid-out WebView of [contentHeightCssPx] fills.
 *
 * One pixel of slack, like the layout's own pagination script: a sheet is
 * rarely a whole number of pixels tall (A4 is 1122.52 px), the view
 * measures to the next whole pixel, and without the slack that last
 * fraction would print a blank extra page. Never fewer than one.
 */
internal fun pdfPageCount(contentHeightCssPx: Int, pageHeightCssPx: Double): Int =
    max(1, ceil((contentHeightCssPx - 1) / pageHeightCssPx).toInt())

/**
 * Has pagination settled? Two polls in a row saw the same, fully loaded frame
 * count: every frame has loaded (`current` is -1 while one has not) and the
 * layout script is no longer adding sheets.
 */
internal fun paginationSettled(previous: Int, current: Int): Boolean =
    current >= 0 && current == previous
