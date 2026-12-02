/// Represents a 1-bit raster image for thermal printing
#[derive(Debug, Clone)]
pub struct RasterImage {
    pub width: usize,
    pub height: usize,
    pub dots: Vec<u8>, // 1 bit per pixel, packed into bytes (8 pixels per byte)
}

/// How a greyscale screenshot becomes printer dots. The default reproduces
/// the original fixed-threshold conversion exactly, so stored printers and
/// existing output are unchanged until someone picks a different setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binarization {
    pub mode: BinarizationMode,
    pub threshold: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BinarizationMode {
    Threshold,
    Dither,
}

/// Tallest screenshot surface any capture path will ask a browser or
/// WebView for. Taller viewports give blank or partial PNGs, so every path
/// (one-shot Edge/Chromium, persistent CDP, Android) refuses above it.
/// The Android plugin mirrors this value in `MAX_CAPTURE_HEIGHT_PX`.
pub const MAX_CAPTURE_HEIGHT_PX: usize = 16_000;

/// How many sheets of `sheet_h_px` dots fit in one capture. This, not the
/// 200-sheet job cap, is the limit that bites on tall labels: a 100 x 150 mm
/// label at 203 dpi is about 1,200 px, so about 13 sheets.
pub fn max_sheets_for_capture(sheet_h_px: usize) -> usize {
    MAX_CAPTURE_HEIGHT_PX / sheet_h_px.max(1)
}

/// The refusal for a job whose sheets do not fit one capture. It names the
/// per-job sheet count for this label size so the person knows how far to
/// split the job.
pub fn capture_limit_message(sheets: usize, sheet_h_px: usize) -> String {
    let capture_h = sheet_h_px.saturating_mul(sheets);
    format!(
        "job needs {capture_h} px of screenshot surface (limit {MAX_CAPTURE_HEIGHT_PX} px); \
         this label size fits {} sheets per job, so print fewer sheets at a time",
        max_sheets_for_capture(sheet_h_px)
    )
}

impl Default for Binarization {
    fn default() -> Self {
        Self {
            mode: BinarizationMode::Threshold,
            threshold: 128,
        }
    }
}

impl Binarization {
    /// Read `{"binarization":{"mode":"…","threshold":N}}` from a printer's
    /// `default_settings_json`. Unknown or malformed values fall back to the
    /// original conversion instead of failing a print.
    pub fn from_settings_json(raw: Option<&str>) -> Self {
        let Some(raw) = raw else {
            return Self::default();
        };
        let Ok(root) = serde_json::from_str::<serde_json::Value>(raw) else {
            return Self::default();
        };
        let Some(value) = root.get("binarization") else {
            return Self::default();
        };
        serde_json::from_value::<Self>(value.clone()).unwrap_or_default()
    }
}

impl RasterImage {
    pub fn new(width: usize, height: usize) -> Self {
        let bytes_per_row = width.div_ceil(8);
        Self {
            width,
            height,
            dots: vec![0u8; bytes_per_row * height],
        }
    }

    /// Build a raster from already-packed 1-bit dots (8 per byte, MSB
    /// first) — the path the Android WebView render takes, where the
    /// device packs the dots itself (PLAN §4). `None` when the byte count
    /// does not match the dimensions, so a truncated or corrupted file can
    /// never reach a head as a plausible-looking raster.
    pub fn from_packed(width: usize, height: usize, dots: Vec<u8>) -> Option<Self> {
        let bytes_per_row = width.div_ceil(8);
        if dots.len() != bytes_per_row * height {
            return None;
        }
        Some(Self {
            width,
            height,
            dots,
        })
    }

    pub fn get_bit(&self, x: usize, y: usize) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        let idx = y * self.width.div_ceil(8) + (x / 8);
        let bit = 7 - (x % 8);
        (self.dots[idx] >> bit) & 1 == 1
    }

    pub fn set_bit(&mut self, x: usize, y: usize, value: bool) {
        if x >= self.width || y >= self.height {
            return;
        }
        let idx = y * self.width.div_ceil(8) + (x / 8);
        let bit = 7 - (x % 8);
        if value {
            self.dots[idx] |= 1 << bit;
        } else {
            self.dots[idx] &= !(1 << bit);
        }
    }

    /// Apply threshold: convert grayscale to 1-bit
    pub fn threshold(&mut self, grayscale: &[u8], width: usize, height: usize, threshold: u8) {
        for y in 0..height {
            for x in 0..width {
                let idx = y * width + x;
                if idx < grayscale.len() {
                    self.set_bit(x, y, grayscale[idx] < threshold);
                }
            }
        }
    }

    /// Floyd-Steinberg dithering for better tonal reproduction
    pub fn floyd_steinberg(&mut self, grayscale: &[u8], width: usize, height: usize) {
        let mut pixels: Vec<i32> = grayscale.iter().map(|&v| v as i32).collect();

        for y in 0..height {
            for x in 0..width {
                let idx = y * width + x;
                if idx >= pixels.len() {
                    continue;
                }
                let old = pixels[idx];
                let new = if old < 128 { 0i32 } else { 255i32 };
                self.set_bit(x, y, old < 128);
                let err = old - new;

                if x + 1 < width {
                    pixels[idx + 1] = (pixels[idx + 1] + err * 7 / 16).clamp(0, 255);
                }
                if y + 1 < height && x > 0 {
                    pixels[idx + width - 1] =
                        (pixels[idx + width - 1] + err * 3 / 16).clamp(0, 255);
                }
                if y + 1 < height {
                    pixels[idx + width] = (pixels[idx + width] + err * 5 / 16).clamp(0, 255);
                }
                if y + 1 < height && x + 1 < width {
                    pixels[idx + width + 1] = (pixels[idx + width + 1] + err / 16).clamp(0, 255);
                }
            }
        }
    }

    /// Pack into bytes for sending to printer
    pub fn to_bytes(&self) -> Vec<u8> {
        self.dots.clone()
    }

    /// Scale image to target width maintaining aspect ratio
    pub fn scale_to_width(&mut self, target_width: usize) {
        if target_width == self.width {
            return;
        }
        let scale = target_width as f64 / self.width as f64;
        let new_height = (self.height as f64 * scale) as usize;
        let new_height = new_height.max(1);

        // Nearest neighbor scaling
        let new_bytes_per_row = target_width.div_ceil(8);
        let mut new_dots = vec![0u8; new_bytes_per_row * new_height];

        for y in 0..new_height {
            for x in 0..target_width {
                let src_x = (x as f64 / scale) as usize;
                let src_y = (y as f64 / scale) as usize;
                let src_idx = src_y * self.width.div_ceil(8) + (src_x / 8);
                let src_bit = 7 - (src_x % 8);

                if src_x < self.width && src_y < self.height {
                    let bit = (self.dots[src_idx] >> src_bit) & 1;
                    let new_idx = y * new_bytes_per_row + (x / 8);
                    let new_bit = 7 - (x % 8);
                    if bit == 1 {
                        new_dots[new_idx] |= 1 << new_bit;
                    }
                }
            }
        }

        self.width = target_width;
        self.height = new_height;
        self.dots = new_dots;
    }
}

/// Thermal printer dot widths by paper size
pub fn dot_width_for_paper(paper_mm: usize) -> usize {
    match paper_mm {
        58 => 384,
        80 => 576,
        100 => 820,
        _ => 384,
    }
}

/// Convert a physical dimension to printer dots at `dpi` (P4).
///
/// The browser is asked to rasterize at exactly this resolution, so 1 px
/// = 1 dot on the head.
pub fn dots_for_mm(mm: f64, dpi: u32) -> usize {
    ((mm * f64::from(dpi)) / 25.4).round().max(1.0) as usize
}

/// Dots across the raster for a job of `paper_w_mm` on a printer speaking
/// `language`.
///
/// Receipt (ESC/POS) heads are narrower than the roll they take: a 58 mm
/// roll has a 384-dot head and an 80 mm roll a 576-dot head, not the
/// 464 / 639 dots that millimetres x dpi gives. Asking for the geometric
/// width makes the right edge clip or wrap, so for the standard receipt
/// widths at the usual 203 dpi the head's real dot count is used and the
/// layout is scaled onto it (`layout::fit_to_dots`). Everything else —
/// label languages, other dpi, other widths — keeps the plain
/// millimetres-to-dots conversion.
pub fn raster_width_dots(
    language: &crate::transport::PrinterLanguage,
    paper_w_mm: f64,
    dpi: u32,
) -> usize {
    let geometric = dots_for_mm(paper_w_mm, dpi);
    if !matches!(language, crate::transport::PrinterLanguage::Escpos) || dpi != 203 {
        return geometric;
    }
    let nearest = paper_w_mm.round();
    if (paper_w_mm - nearest).abs() > 0.5 || !matches!(nearest as i64, 58 | 80 | 100) {
        return geometric;
    }
    dot_width_for_paper(nearest as usize).min(geometric)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::PrinterLanguage;

    #[test]
    fn capture_limit_follows_the_sheet_height() {
        // 100 x 150 mm at 203 dpi.
        let h = dots_for_mm(150.0, 203);
        assert_eq!(max_sheets_for_capture(h), 13);
        // 40 x 30 mm at 203 dpi.
        assert_eq!(max_sheets_for_capture(240), 66);
        // A sheet taller than the surface fits zero; never divide by zero.
        assert_eq!(max_sheets_for_capture(MAX_CAPTURE_HEIGHT_PX + 1), 0);
        assert_eq!(max_sheets_for_capture(0), MAX_CAPTURE_HEIGHT_PX);
    }

    #[test]
    fn capture_limit_message_names_the_fit() {
        let msg = capture_limit_message(14, 1200);
        assert!(msg.contains("16800 px"), "{msg}");
        assert!(msg.contains("fits 13 sheets"), "{msg}");
        assert!(msg.contains("print fewer sheets"), "{msg}");
    }

    #[test]
    fn binarization_defaults_to_the_original_threshold() {
        assert_eq!(
            Binarization::from_settings_json(None),
            Binarization::default()
        );
        assert_eq!(
            Binarization::from_settings_json(Some("{}")),
            Binarization::default()
        );
        assert_eq!(
            Binarization::from_settings_json(Some(r#"{"binarization":{"bad":1}}"#)),
            Binarization::default()
        );
    }

    #[test]
    fn binarization_is_read_from_printer_settings() {
        let b = Binarization::from_settings_json(Some(
            r#"{"tspl":{"density":5},"binarization":{"mode":"dither","threshold":90}}"#,
        ));
        assert_eq!(b.mode, BinarizationMode::Dither);
        assert_eq!(b.threshold, 90);
    }

    /// Receipt heads are narrower than millimetres x dpi: 58 mm -> 384
    /// dots, 80 mm -> 576. Labels and other dpi keep the geometric width.
    #[test]
    fn escpos_receipt_widths_use_the_head_dot_count() {
        assert_eq!(raster_width_dots(&PrinterLanguage::Escpos, 58.0, 203), 384);
        assert_eq!(raster_width_dots(&PrinterLanguage::Escpos, 80.0, 203), 576);
        // Label languages are untouched.
        assert_eq!(raster_width_dots(&PrinterLanguage::Tspl, 58.0, 203), 464);
        assert_eq!(raster_width_dots(&PrinterLanguage::Zpl, 80.0, 203), 639);
        // Non-standard width or dpi falls back to the geometric width.
        assert_eq!(raster_width_dots(&PrinterLanguage::Escpos, 72.0, 203), 575);
        assert_eq!(raster_width_dots(&PrinterLanguage::Escpos, 58.0, 300), 685);
    }

    /// P4: 40 × 30 mm at the common 203 dpi thermal head is 320 × 240
    /// dots (319.69 × 239.76 rounded) — what the dispatch asks the
    /// rasterizer for.
    #[test]
    fn dots_for_mm_matches_thermal_head_resolutions() {
        assert_eq!(dots_for_mm(40.0, 203), 320);
        assert_eq!(dots_for_mm(30.0, 203), 240);
        assert_eq!(dots_for_mm(58.0, 203), 464);
        assert_eq!(dots_for_mm(100.0, 300), 1181);
        // Degenerate sizes still produce one dot, never zero.
        assert_eq!(dots_for_mm(0.0, 203), 1);
    }
}
