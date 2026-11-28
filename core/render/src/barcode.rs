//! Linear barcodes and QR codes: the module patterns of the `barcoders`
//! and `qrcode` crates, stamped straight into the page as 1-bit dots.
//!
//! The encoders are the old app's print-renderer encoders (REFACTORING
//! decision #13: preview and print must agree on what a symbol is).
//! A value a symbology cannot encode — a check digit that does not
//! match, an odd ITF length, non-ASCII Code 128 — draws nothing, the
//! same as an empty value: an unprintable field must not fail the job.

use barcoders::sym::{
    codabar::Codabar, code128::Code128, code39::Code39, code93::Code93, ean13::EAN13, ean8::EAN8,
    tf::TF,
};
use pn_scene::{Align, BarcodeKind, TextStyle};
use qrcode::{Color, EcLevel, QrCode};
use rxing::{BarcodeFormat, MultiFormatWriter, Writer};

use crate::draw::Renderer;
use crate::geometry::dots_for_mm;

/// Quiet zone on each side of a linear barcode, in modules.
pub const QUIET_MODULES: usize = 10;
/// Quiet zone around a QR code, in modules (the spec asks for 4).
pub const QR_QUIET_MODULES: usize = 4;
/// Quiet zone around a 2-D symbol, in modules.
pub const MATRIX_QUIET_MODULES: usize = 4;

/// A module matrix from the `rxing` writer, cropped to the symbol and
/// downsampled to one dot per module. PDF417 is rectangular, so the two
/// dimensions are kept separately.
struct Matrix {
    cols: usize,
    rows: usize,
    /// Module height divided by module width. PDF417's writer scales
    /// modules 1:4; the square symbologies use 1.
    aspect: f64,
    modules: Vec<u8>,
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// Encode a symbology `rxing` supplies: Data Matrix, PDF417, Aztec,
/// UPC-E and ITF-14. Linear formats return a one-row matrix.
fn encode_matrix(kind: &BarcodeKind, value: &str) -> Option<Matrix> {
    let format = match kind {
        BarcodeKind::DataMatrix => BarcodeFormat::DATA_MATRIX,
        BarcodeKind::Pdf417 => BarcodeFormat::PDF_417,
        BarcodeKind::Aztec => BarcodeFormat::AZTEC,
        BarcodeKind::Upce => BarcodeFormat::UPC_E,
        BarcodeKind::Itf14 => return None, // handled by `barcoders` below
        _ => return None,
    };
    let m = MultiFormatWriter.encode(value, &format, 400, 200).ok()?;
    let [x0, y0, bw, bh] = m.getEnclosingRectangle()?;
    let (x0, y0, bw, bh) = (x0 as usize, y0 as usize, bw as usize, bh as usize);
    // Horizontal and vertical runs scale differently for PDF417 (1:4),
    // so they must be measured separately. A single GCD would report
    // four times as many rows as the symbol actually has.
    let mut scale_x = 0usize;
    for y in y0..y0 + bh {
        let mut x = x0;
        while x < x0 + bw {
            let dark = m.get(x as u32, y as u32);
            let mut end = x;
            while end < x0 + bw && m.get(end as u32, y as u32) == dark {
                end += 1;
            }
            scale_x = gcd(scale_x, end - x);
            x = end;
        }
    }
    let mut scale_y = 0usize;
    for x in x0..x0 + bw {
        let mut y = y0;
        while y < y0 + bh {
            let dark = m.get(x as u32, y as u32);
            let mut end = y;
            while end < y0 + bh && m.get(x as u32, end as u32) == dark {
                end += 1;
            }
            scale_y = gcd(scale_y, end - y);
            y = end;
        }
    }
    if scale_x == 0 || scale_y == 0 {
        return None;
    }
    let cols = bw / scale_x;
    let rows = bh / scale_y;
    let aspect = scale_y as f64 / scale_x as f64;
    let mut modules = Vec::with_capacity(cols * rows);
    for y in 0..rows {
        for x in 0..cols {
            modules.push(m.get((x0 + x * scale_x) as u32, (y0 + y * scale_y) as u32) as u8);
        }
    }
    Some(Matrix {
        cols,
        rows,
        aspect,
        modules,
    })
}

/// A GTIN-14 number with a valid check digit, for ITF-14.
fn itf14_digits(value: &str) -> Option<String> {
    if value.len() != 13 && value.len() != 14 {
        return None;
    }
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let body = &value[..13];
    let sum: u32 = body
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let digit = (b - b'0') as u32;
            if i % 2 == 0 {
                digit * 3
            } else {
                digit
            }
        })
        .sum();
    let check = (10 - sum % 10) % 10;
    if value.len() == 14 && value.as_bytes()[13] != b'0' + check as u8 {
        return None;
    }
    Some(format!("{body}{check}"))
}

/// A 2-D symbol's module grid, for the editor's symbol probe. `rows`
/// differs from `cols` for PDF417, which is rectangular.
pub struct MatrixEncoding {
    pub cols: usize,
    pub rows: usize,
    /// Module height / width; 4 for PDF417, 1 for square symbols.
    pub aspect: f64,
    pub modules: Vec<u8>,
}

/// The module matrix of a 2-D symbology, for the editor's symbol probe.
pub fn matrix_encoding(kind: &BarcodeKind, value: &str) -> Option<MatrixEncoding> {
    encode_matrix(kind, value).map(|m| MatrixEncoding {
        cols: m.cols,
        rows: m.rows,
        aspect: m.aspect,
        modules: m.modules,
    })
}

impl Renderer {
    /// A 1-D barcode in a box at `(x_mm, y_mm)` of `w_mm` × `h_mm`.
    /// The bars span the box width (quiet zone included) and its height,
    /// or all but the bottom text band when `show_text`; the value is
    /// drawn centered in that band. Nothing is drawn when the value is
    /// empty or the symbology cannot encode it.
    #[allow(clippy::too_many_arguments)] // mirrors PlacedKind::Barcode
    pub fn draw_barcode(
        &mut self,
        x_mm: f32,
        y_mm: f32,
        w_mm: f32,
        h_mm: f32,
        kind: &BarcodeKind,
        value: &str,
        show_text: bool,
    ) {
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        if matches!(
            kind,
            BarcodeKind::DataMatrix | BarcodeKind::Pdf417 | BarcodeKind::Aztec
        ) {
            self.draw_matrix_barcode(x_mm, y_mm, w_mm, h_mm, kind, value);
            return;
        }
        let Some(modules) = barcode_modules(kind, value) else {
            return;
        };
        let box_w = dots_for_mm(w_mm, self.dpi) as i64;
        let box_h = dots_for_mm(h_mm, self.dpi) as i64;
        if box_w <= 0 || box_h <= 0 {
            return;
        }
        let (bar_h_mm, text_mm) = if show_text {
            let text_mm = (0.3 * h_mm).min(2.5);
            (h_mm - text_mm, text_mm)
        } else {
            (h_mm, 0.0)
        };

        // One module may be a fraction of a dot; round each edge so a
        // dark run never loses a dot to rounding.
        let total = (modules.len() + 2 * QUIET_MODULES) as f64;
        let mod_w = box_w as f64 / total;
        let bar_x = crate::geometry::signed_dots(x_mm, self.dpi);
        let bar_y = crate::geometry::signed_dots(y_mm, self.dpi);
        let bar_h = (bar_h_mm as f64 * self.dpi as f64 / 25.4).round() as i64;
        let mut i = 0;
        while i < modules.len() {
            if modules[i] == 1 {
                let start = i;
                while i < modules.len() && modules[i] == 1 {
                    i += 1;
                }
                let x0 = bar_x + ((start + QUIET_MODULES) as f64 * mod_w).round() as i64;
                let x1 = bar_x + ((i + QUIET_MODULES) as f64 * mod_w).round() as i64;
                self.fill(x0, bar_y, x1, bar_y + bar_h);
            } else {
                i += 1;
            }
        }

        if text_mm > 0.0 {
            let style = TextStyle {
                size_mm: (0.2 * h_mm).clamp(1.2, 2.5),
                font: None,
                bold: false,
                italic: false,
                align: Align::Center,
                ..Default::default()
            };
            self.draw_text(x_mm, y_mm + bar_h_mm, w_mm, text_mm, value, &style);
        }
    }

    /// A Data Matrix / PDF417 / Aztec symbol inside the box at
    /// `(x_mm, y_mm)` of `w_mm` × `h_mm`. Modules stay square and the
    /// symbol is centred in the box, so a rectangular PDF417 neither
    /// overflows its element nor gets stretched.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_matrix_barcode(
        &mut self,
        x_mm: f32,
        y_mm: f32,
        w_mm: f32,
        h_mm: f32,
        kind: &BarcodeKind,
        value: &str,
    ) {
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        let Some(matrix) = encode_matrix(kind, value) else {
            return;
        };
        let box_w = dots_for_mm(w_mm, self.dpi) as i64;
        let box_h = dots_for_mm(h_mm, self.dpi) as i64;
        if box_w <= 0 || box_h <= 0 || matrix.cols == 0 || matrix.rows == 0 {
            return;
        }
        let cols = (matrix.cols + 2 * MATRIX_QUIET_MODULES) as f64;
        let rows = (matrix.rows + 2 * MATRIX_QUIET_MODULES) as f64;
        let aspect = matrix.aspect.max(0.1);
        // Choose the module width that fits both axes; PDF417 modules are
        // four times taller than wide, so its height needs more room.
        let cell_w = (box_w as f64 / cols).min(box_h as f64 / (rows * aspect));
        if cell_w <= 0.0 {
            return;
        }
        let cell_h = cell_w * aspect;
        let symbol_w = cell_w * matrix.cols as f64;
        let symbol_h = cell_h * matrix.rows as f64;
        let left = (box_w as f64 - symbol_w) / 2.0;
        let top = (box_h as f64 - symbol_h) / 2.0;
        let x0 = crate::geometry::signed_dots(x_mm, self.dpi);
        let y0 = crate::geometry::signed_dots(y_mm, self.dpi);
        for (i, &on) in matrix.modules.iter().enumerate() {
            if on == 0 {
                continue;
            }
            let col = i % matrix.cols;
            let row = i / matrix.cols;
            let px = x0 + (left + (col + MATRIX_QUIET_MODULES) as f64 * cell_w).round() as i64;
            let py = y0 + (top + (row + MATRIX_QUIET_MODULES) as f64 * cell_h).round() as i64;
            let px1 = x0 + (left + (col + MATRIX_QUIET_MODULES + 1) as f64 * cell_w).round() as i64;
            let py1 = y0 + (top + (row + MATRIX_QUIET_MODULES + 1) as f64 * cell_h).round() as i64;
            self.fill(px, py, px1, py1);
        }
    }

    /// A QR code, `h_mm` square at `(x_mm, y_mm)` — error correction M,
    /// quiet zone included. Nothing is drawn when the value is empty or
    /// too long for the smallest code.
    pub fn draw_qr(&mut self, x_mm: f32, y_mm: f32, h_mm: f32, value: &str) {
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        let Some(m) = qr_matrix(value) else {
            return;
        };
        let box_dots = dots_for_mm(h_mm, self.dpi) as i64;
        if box_dots <= 0 {
            return;
        }
        let side = m.side as i64;
        let total = (side + 2 * QR_QUIET_MODULES as i64) as f64;
        let cell = box_dots as f64 / total;
        let x0 = crate::geometry::signed_dots(x_mm, self.dpi);
        let y0 = crate::geometry::signed_dots(y_mm, self.dpi);
        for y in 0..side {
            for x in 0..side {
                if m.modules[(y as usize) * (side as usize) + x as usize] == 0 {
                    continue;
                }
                let cx = x + QR_QUIET_MODULES as i64;
                let cy = y + QR_QUIET_MODULES as i64;
                let x = x0 + (cx as f64 * cell).round() as i64;
                let y = y0 + (cy as f64 * cell).round() as i64;
                let x1 = x0 + ((cx + 1) as f64 * cell).round() as i64;
                let y1 = y0 + ((cy + 1) as f64 * cell).round() as i64;
                self.fill(x, y, x1, y1);
            }
        }
    }
}

/// The module width of a linear symbol at the renderer's quiet zones:
/// the pattern's dark/light runs plus 10 quiet modules on each side.
/// `None` when the value is empty or the symbology cannot carry it —
/// the same rules the raster renderer applies, so the native encoders'
/// sizing agrees with the preview.
pub fn barcode_module_count(kind: &BarcodeKind, value: &str) -> Option<usize> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    barcode_modules(kind, value).map(|m| m.len() + 2 * QUIET_MODULES)
}

/// A QR code's matrix at error correction M: its side in modules and
/// the dark/light cells, row-major (`1` dark, `0` light), quiet zone
/// excluded. `None` when the value is empty or too long for the
/// largest code.
#[derive(Debug, PartialEq)]
pub struct QrMatrix {
    pub side: usize,
    pub modules: Vec<u8>,
}

/// The side of a QR matrix in modules, at error correction M (the
/// renderer's level), quiet zone excluded. `None` when the value is
/// empty or too long for the largest code.
pub fn qr_module_side(value: &str) -> Option<usize> {
    qr_matrix(value).map(|m| m.side)
}

/// The QR matrix a value draws at, at the renderer's error correction
/// level (M). `draw_qr` draws from this, so the editor's canvas and
/// the print cannot disagree.
pub fn qr_matrix(value: &str) -> Option<QrMatrix> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let code = QrCode::with_error_correction_level(value.as_bytes(), EcLevel::M).ok()?;
    let side = code.width();
    let modules = code
        .to_colors()
        .into_iter()
        .map(|c| (c == Color::Dark) as u8)
        .collect();
    Some(QrMatrix { side, modules })
}

/// Encode `value` as the dark/light module pattern of a linear
/// symbology: `1` dark, `0` light, quiet zone excluded. `None` when the
/// symbology cannot carry the value. `draw_barcode` draws from this, so
/// the editor's canvas and the print cannot disagree.
pub fn barcode_modules(kind: &BarcodeKind, value: &str) -> Option<Vec<u8>> {
    let all_digits = value.chars().all(|c| c.is_ascii_digit());
    match kind {
        // Code 128 needs a character-set prefix; Ɓ selects set B
        // (ASCII 32–127).
        BarcodeKind::Code128 => {
            if !value.is_ascii() {
                return None;
            }
            Code128::new(format!("\u{0181}{value}"))
                .ok()
                .map(|b| b.encode())
        }
        BarcodeKind::Code39 => Code39::new(value.to_uppercase()).ok().map(|b| b.encode()),
        BarcodeKind::Code93 => Code93::new(value.to_uppercase()).ok().map(|b| b.encode()),
        // The encoders accept a missing check digit and add it; templates
        // must supply the full number, as the scene's validation requires.
        BarcodeKind::Ean13 if all_digits && value.len() == 13 => {
            EAN13::new(value).ok().map(|b| b.encode())
        }
        BarcodeKind::Ean8 if all_digits && (value.len() == 7 || value.len() == 8) => {
            EAN8::new(value).ok().map(|b| b.encode())
        }
        // UPC-A is EAN-13 with a leading zero.
        BarcodeKind::Upca if all_digits && value.len() == 12 => {
            EAN13::new(format!("0{value}")).ok().map(|b| b.encode())
        }
        BarcodeKind::Itf if all_digits && value.len().is_multiple_of(2) => {
            TF::interleaved(value).ok().map(|b| b.encode())
        }
        BarcodeKind::Codabar => Codabar::new(value.to_uppercase()).ok().map(|b| b.encode()),
        BarcodeKind::Upce => {
            let matrix = encode_matrix(kind, value)?;
            Some(matrix.modules[..matrix.cols].to_vec())
        }
        BarcodeKind::Itf14 => TF::interleaved(itf14_digits(value)?)
            .ok()
            .map(|b| b.encode()),
        // 2-D kinds are drawn by `draw_matrix_barcode`, not as a 1-D run.
        BarcodeKind::DataMatrix | BarcodeKind::Pdf417 | BarcodeKind::Aztec => None,
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bitmap::Bitmap;
    use crate::draw::Renderer;
    use rxing::{
        common::GlobalHistogramBinarizer, BinaryBitmap, MultiFormatReader, RGBLuminanceSource,
        Reader,
    };

    fn parse_kind(s: &str) -> BarcodeKind {
        match s {
            "code128" => BarcodeKind::Code128,
            "code39" => BarcodeKind::Code39,
            "code93" => BarcodeKind::Code93,
            "ean13" => BarcodeKind::Ean13,
            "ean8" => BarcodeKind::Ean8,
            "upca" => BarcodeKind::Upca,
            "itf" => BarcodeKind::Itf,
            "codabar" => BarcodeKind::Codabar,
            "upce" => BarcodeKind::Upce,
            "itf14" => BarcodeKind::Itf14,
            "datamatrix" => BarcodeKind::DataMatrix,
            "pdf417" => BarcodeKind::Pdf417,
            "aztec" => BarcodeKind::Aztec,
            other => panic!("no such kind: {other}"),
        }
    }

    /// The page's dots as ARGB pixels upscaled `K` times: what a scanner
    /// would see.
    fn page_pixels(p: &Bitmap, k: u32) -> Vec<u32> {
        let (w, h) = (p.width() * k, p.height() * k);
        let mut out = vec![0xFFFF_FFFFu32; (w * h) as usize];
        for y in 0..p.height() {
            for x in 0..p.width() {
                if p.get(x, y) {
                    for ky in 0..k {
                        for kx in 0..k {
                            out[((y * k + ky) as usize) * w as usize + (x * k + kx) as usize] =
                                0xFF_00_00_00;
                        }
                    }
                }
            }
        }
        out
    }

    /// Decode a rendered page with a multi-format reader: the round-trip
    /// proof that what the renderer draws is a scannable symbol. The
    /// detector's binarizer has scale-dependent blind spots (PDF417 at
    /// 8×, 1-D codes at 1×), so try a few rasterisations before giving up.
    fn decode(p: &Bitmap) -> String {
        let mut last = String::new();
        for k in [8u32, 4, 2, 1] {
            let pixels = page_pixels(p, k);
            let w = (p.width() * k) as usize;
            let h = (p.height() * k) as usize;
            let source = match RGBLuminanceSource::new_with_width_height_pixels(w, h, &pixels) {
                Ok(s) => s,
                Err(e) => panic!("rasterize the page: {e}"),
            };
            let mut bitmap = BinaryBitmap::new(GlobalHistogramBinarizer::new(source));
            match MultiFormatReader::default().decode(&mut bitmap) {
                Ok(r) => return r.getText().to_string(),
                Err(e) => last = e.to_string(),
            }
        }
        panic!("decode the page: {last}")
    }

    /// The expected scanner payload for a rendered barcode box.
    fn render_barcode(kind: &str, value: &str, show_text: bool) -> Bitmap {
        let mut r = Renderer::new(203, dots_for_mm(60.0, 203), dots_for_mm(20.0, 203));
        r.draw_barcode(2.0, 2.0, 50.0, 10.0, &parse_kind(kind), value, show_text);
        r.into_page()
    }

    /// Every shipped symbology renders a scannable symbol that decodes
    /// back to the value.
    #[test]
    fn every_symbology_round_trips_through_a_scanner() {
        for (kind, value) in [
            ("code128", "HELLO123"),
            ("code39", "HELLO-123"),
            ("code93", "HELLO123"),
            ("ean13", "5901234123457"),
            ("upca", "036000291452"),
            ("itf", "1234567890"),
            ("upce", "0123456"),
            ("itf14", "10012345000017"),
        ] {
            let page = render_barcode(kind, value, false);
            // A UPC-E symbol carries a computed check digit; scanners
            // report the 8-digit form even when the author typed seven.
            let expected = if kind == "upce" { "01234565" } else { value };
            assert_eq!(decode(&page), expected, "{kind} ({value})");
        }
    }

    /// A QR code renders a scannable code that decodes back to the value.
    #[test]
    fn a_qr_code_round_trips_through_a_scanner() {
        let mut r = Renderer::new(203, dots_for_mm(30.0, 203), dots_for_mm(30.0, 203));
        r.draw_qr(2.0, 2.0, 20.0, "https://example.com/o/1042");
        assert_eq!(decode(&r.into_page()), "https://example.com/o/1042");
    }

    /// An empty or unencodable value draws nothing rather than failing
    /// the job.
    #[test]
    fn empty_or_unencodable_values_draw_nothing() {
        let blank = || Renderer::new(203, 200, 100);
        let mut r = blank();
        r.draw_barcode(2.0, 2.0, 50.0, 10.0, &BarcodeKind::Code128, "   ", false);
        assert_eq!(r.page().to_bytes(), &[0; 2500]);
        let mut r = blank();
        r.draw_barcode(
            2.0,
            2.0,
            50.0,
            10.0,
            &BarcodeKind::Ean13,
            "59012341234",
            false,
        );
        assert_eq!(r.page().to_bytes(), &[0; 2500]);
        let mut r = blank();
        r.draw_barcode(
            2.0,
            2.0,
            50.0,
            10.0,
            &BarcodeKind::Code128,
            "プリント",
            false,
        );
        assert_eq!(r.page().to_bytes(), &[0; 2500]);
        let mut r = blank();
        r.draw_qr(2.0, 2.0, 20.0, "  ");
        assert_eq!(r.page().to_bytes(), &[0; 2500]);
    }

    /// The digit symbologies keep the scene's validation: EAN-13 and
    /// UPC-A want their full numbers with a matching check digit, ITF an
    /// even count of digits.
    #[test]
    fn digit_symbologies_validate_length_and_check_digit() {
        let inks = |kind, value| {
            let p = render_barcode(kind, value, false);
            p.to_bytes().iter().any(|&b| b != 0)
        };
        assert!(inks("ean13", "5901234123457"));
        assert!(!inks("ean13", "5901234123458")); // check digit off by one
        assert!(!inks("ean13", "590123412345")); // 12 digits
        assert!(inks("upca", "036000291452"));
        assert!(!inks("upca", "03600029145")); // 11 digits
        assert!(inks("itf", "1234567890"));
        assert!(!inks("itf", "123456789")); // odd count
        assert!(inks("ean8", "96385074"));
        assert!(!inks("ean8", "96385075")); // check digit off by one
        assert!(inks("codabar", "A1234B"));
        assert!(!inks("codabar", "E1234A")); // invalid start character
    }

    /// The 2-D symbologies decode back to their value from the dots the
    /// renderer stamps — including rectangular PDF417, whose module grid
    /// is not square.

    #[test]
    fn pdf417_keeps_its_wide_and_short_module_grid() {
        let m = encode_matrix(&BarcodeKind::Pdf417, "HELLO").unwrap();
        assert_eq!(m.cols, 103);
        assert_eq!(m.rows, 6);
        assert_eq!(m.aspect, 4.0);
        assert_eq!(m.modules.len(), 103 * 6);
    }

    #[test]
    fn two_d_symbols_round_trip_through_a_scanner() {
        for (kind, value) in [
            (BarcodeKind::DataMatrix, "HELLO"),
            (BarcodeKind::Pdf417, "HELLO"),
            (BarcodeKind::Aztec, "HELLO"),
        ] {
            let mut r = Renderer::new(203, dots_for_mm(44.0, 203), dots_for_mm(24.0, 203));
            r.draw_barcode(2.0, 2.0, 40.0, 20.0, &kind, value, false);
            assert_eq!(decode(&r.into_page()), value, "{kind:?}");
        }
    }

    #[test]
    fn itf14_check_digit_is_enforced() {
        assert_eq!(
            itf14_digits("10012345000017").as_deref(),
            Some("10012345000017")
        );
        assert_eq!(itf14_digits("10012345000011"), None);
    }

    #[test]
    fn upce_itf14_and_2d_symbols_render() {
        let inks = |kind, value| {
            let p = render_barcode(kind, value, false);
            p.to_bytes().iter().any(|&b| b != 0)
        };
        assert!(inks("upce", "0123456"));
        assert!(inks("itf14", "10012345000017"));
        assert!(!inks("itf14", "10012345000011")); // bad check digit
        for kind in ["datamatrix", "pdf417", "aztec"] {
            assert!(inks(kind, "HELLO"), "{kind} produced no dots");
        }
    }

    /// The module-count helpers agree with the renderer's rules: a
    /// scannable value counts pattern plus 20 quiet modules, and an
    /// empty or unencodable value is `None` — the same value the
    /// native encoders will skip rather than emit.
    #[test]
    fn the_module_helpers_match_the_renderers_rules() {
        assert!(barcode_module_count(&BarcodeKind::Code128, "HELLO123").is_some());
        assert!(barcode_module_count(&BarcodeKind::Ean13, "5901234123457").is_some());
        assert!(barcode_module_count(&BarcodeKind::Code128, "").is_none());
        assert!(barcode_module_count(&BarcodeKind::Code128, "   ").is_none());
        assert!(barcode_module_count(&BarcodeKind::Ean13, "59012341234").is_none());
        assert!(barcode_module_count(&BarcodeKind::Code128, "プリント").is_none());
        // The count is pattern plus the two quiet zones.
        let count = barcode_module_count(&BarcodeKind::Code128, "HELLO123").unwrap();
        let pattern = barcode_modules(&BarcodeKind::Code128, "HELLO123").unwrap();
        assert_eq!(count, pattern.len() + 2 * QUIET_MODULES);

        assert_eq!(qr_module_side(""), None);
        assert_eq!(qr_module_side("  "), None);
        // The same level the renderer draws at (M).
        let side = qr_module_side("https://example.com/o/1042").unwrap();
        let code =
            QrCode::with_error_correction_level(b"https://example.com/o/1042", EcLevel::M).unwrap();
        assert_eq!(side, code.width());
    }

    /// The known values give the module counts the symbologies define:
    /// Code 128 is 11 modules per character plus a 13-module stop,
    /// EAN-13 a fixed 95.
    #[test]
    fn known_values_give_their_module_counts() {
        // Start B + 8 data + check, each 11 modules, plus the 13 stop.
        assert_eq!(
            barcode_modules(&BarcodeKind::Code128, "HELLO123")
                .unwrap()
                .len(),
            123
        );
        assert_eq!(
            barcode_module_count(&BarcodeKind::Code128, "HELLO123"),
            Some(143)
        );
        assert_eq!(
            barcode_modules(&BarcodeKind::Ean13, "5901234123457")
                .unwrap()
                .len(),
            95
        );
        // The same rules as the renderer: unencodable is `None`.
        assert_eq!(barcode_modules(&BarcodeKind::Ean13, "5901234123458"), None);
        assert_eq!(barcode_modules(&BarcodeKind::Itf, "12345"), None);
        assert_eq!(barcode_modules(&BarcodeKind::Code128, "プリント"), None);
    }

    /// A short value is a version-one QR: a 21-module side whose
    /// corners carry the finder pattern the scanner locks onto.
    #[test]
    fn a_short_value_is_a_version_one_qr() {
        let m = qr_matrix("HELLO").unwrap();
        assert_eq!(m.side, 21);
        assert_eq!(m.modules.len(), 21 * 21);
        // Top-left finder: a 7-module ring on a light border.
        assert_eq!(&m.modules[0..8], &[1, 1, 1, 1, 1, 1, 1, 0]);
        assert_eq!(&m.modules[21..29], &[1, 0, 0, 0, 0, 0, 1, 0]);
        // Bottom edge of the same finder, six rows down.
        assert_eq!(&m.modules[6 * 21..6 * 21 + 8], &[1, 1, 1, 1, 1, 1, 1, 0]);
        // Byte-mode data past the largest code (2331 bytes at M) is
        // `None` — an é keeps the value out of the more roomy
        // alphanumeric mode.
        assert_eq!(qr_matrix(&"é".repeat(1200)), None);
    }

    /// `draw_barcode` inks exactly the pattern `barcode_modules` gives:
    /// at a box width where one module is a whole number of dots, the
    /// dark runs cover 2 × (the pattern's dark modules) columns.
    #[test]
    fn draw_barcode_inks_the_pattern_it_is_given() {
        let pattern = barcode_modules(&BarcodeKind::Code128, "HELLO123").unwrap();
        let dark = pattern.iter().filter(|&&b| b == 1).count();
        let total = pattern.len() + 2 * QUIET_MODULES; // 143
                                                       // 286 dots wide: exactly two dots per module, no rounding drift.
        let w_mm = (2 * total) as f32 * 25.4 / 203.0;
        let mut r = Renderer::new(203, 320, 100);
        r.draw_barcode(
            2.0,
            1.0,
            w_mm,
            10.0,
            &BarcodeKind::Code128,
            "HELLO123",
            false,
        );
        let p = r.page();
        let mid = 8 + 40; // into the bar band
        let inked = (0..p.width()).filter(|&x| p.get(x, mid)).count();
        assert_eq!(inked, 2 * dark);
    }

    /// And the same for `draw_qr`: at a whole-dots cell size the ink
    /// covers 2×2 dots per dark module of the matrix.
    #[test]
    fn draw_qr_inks_the_matrix_it_is_given() {
        let m = qr_matrix("HELLO").unwrap();
        let dark = m.modules.iter().filter(|&&b| b == 1).count();
        // 58 dots across 29 modules (21 + 2×4 quiet): two dots a cell.
        let h_mm = (2 * (m.side + 2 * QR_QUIET_MODULES)) as f32 * 25.4 / 203.0;
        let mut r = Renderer::new(203, 80, 80);
        r.draw_qr(2.0, 2.0, h_mm, "HELLO");
        let p = r.page();
        let inked = (0..p.height())
            .flat_map(|y| (0..p.width()).map(move |x| (x, y)))
            .filter(|&(x, y)| p.get(x, y))
            .count();
        assert_eq!(inked, 4 * dark);
    }

    /// The symbol stays inside its box, quiet zone and all.
    #[test]
    fn the_barcode_stays_inside_its_box() {
        let mut r = Renderer::new(203, 400, 100);
        r.draw_barcode(
            10.0,
            5.0,
            50.0,
            10.0,
            &BarcodeKind::Code128,
            "HELLO123",
            true,
        );
        let p = r.page();
        let x0 = crate::geometry::signed_dots(10.0, 203) as u32;
        let x1 = crate::geometry::signed_dots(60.0, 203) as u32;
        let y0 = crate::geometry::signed_dots(5.0, 203) as u32;
        for y in 0..p.height() {
            for x in 0..p.width() {
                if p.get(x, y) {
                    assert!(
                        (x0..=x1).contains(&x) && (y0..=y0 + 80).contains(&y),
                        "ink at ({x}, {y}) escapes the box"
                    );
                }
            }
        }
        // and the box is not empty
        assert!(p.to_bytes().iter().any(|&b| b != 0));
    }
}
