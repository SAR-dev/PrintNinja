/**
 * What a thermal head does to a document, mirrored for the Print page:
 * the 1-bit conversion setting a printer carries, the per-job sheet limits
 * the backend enforces, and the readability checks that warn before a
 * design prints as a smudge.
 *
 * The numbers here mirror `render::raster` in Rust (the grayscale formula,
 * `Binarization::default`, `MAX_CAPTURE_HEIGHT_PX`, `MAX_SHEETS_PER_JOB`).
 * They only decide what the UI shows; the backend still enforces its own.
 */

export type BinarizationMode = "threshold" | "dither";

export interface Binarization {
  mode: BinarizationMode;
  /** A pixel darker than this prints; 0–255. Only used by `threshold`. */
  threshold: number;
}

/** The conversion that preserves the original bytes. */
export const DEFAULT_BINARIZATION: Binarization = {
  mode: "threshold",
  threshold: 128,
};

/** `MAX_SHEETS_PER_JOB` in `commands/print.rs`. */
export const MAX_SHEETS_PER_JOB = 200;
/** `MAX_CAPTURE_HEIGHT_PX` in `render/raster.rs`. */
export const MAX_CAPTURE_HEIGHT_PX = 16_000;
/** The dpi a printer row without one is treated as. */
export const DEFAULT_DPI = 203;

/** Dots for a length at a resolution, as `dots_for_mm` in Rust. */
export function dotsForMm(mm: number, dpi: number): number {
  return Math.max(1, Math.round((mm * dpi) / 25.4));
}

/**
 * How many sheets of this height one job can carry: the 200-sheet cap, or
 * fewer when the 16,000 px capture surface is reached first (about 13 sheets
 * of 100 × 150 mm at 203 dpi).
 */
export function maxSheetsPerJob(sheetHeightMm: number, dpi: number): number {
  const byCapture = Math.floor(
    MAX_CAPTURE_HEIGHT_PX / dotsForMm(sheetHeightMm, dpi),
  );
  return Math.min(MAX_SHEETS_PER_JOB, byCapture);
}

/**
 * The `binarization` key of a printer's `default_settings_json`. A missing,
 * malformed or out-of-range value reads as the default, the same leniency the
 * Rust side applies when it prints.
 */
export function readBinarization(
  json: string | null | undefined,
): Binarization {
  if (!json) return DEFAULT_BINARIZATION;
  try {
    const b = (JSON.parse(json) as { binarization?: unknown }).binarization;
    if (!b || typeof b !== "object") return DEFAULT_BINARIZATION;
    const { mode, threshold } = b as { mode?: unknown; threshold?: unknown };
    const t =
      typeof threshold === "number" &&
      Number.isInteger(threshold) &&
      threshold >= 0 &&
      threshold <= 255
        ? threshold
        : DEFAULT_BINARIZATION.threshold;
    return { mode: mode === "dither" ? "dither" : "threshold", threshold: t };
  } catch {
    return DEFAULT_BINARIZATION;
  }
}

// ---------------------------------------------------------------------------
// Readability
// ---------------------------------------------------------------------------

/**
 * Text shorter than this many dots (the em-box, at the printer's dpi) fills
 * in on a thermal head. 18 dots is about 2.2 mm at 203 dpi — 8.3 CSS px.
 */
export const MIN_TEXT_DOTS = 18;

/**
 * A colour at or above this luminance is deliberately white (reversed-out
 * text on a dark block), not a faint gray, so it is never reported.
 */
const WHITE_LUMINANCE = 245;

/** Luminance past which dithering renders a gray as a few scattered dots. */
const DITHER_FAINT_LUMINANCE = 200;

export interface SmallText {
  /** The smallest font size found, in CSS px. */
  px: number;
  /** The same size in printer dots. */
  dots: number;
  /** How many distinct declarations are that small. */
  count: number;
}

export interface FaintColor {
  /** The colour as written, e.g. `#94a3b8`. */
  color: string;
  /** Its luminance, 0–255, rounded as the Rust conversion does. */
  luminance: number;
}

export interface ReadabilityReport {
  smallText: SmallText | null;
  /** Text colours the conversion would turn white, lightest last. */
  faintColors: FaintColor[];
}

export function hasReadabilityIssues(r: ReadabilityReport): boolean {
  return r.smallText !== null || r.faintColors.length > 0;
}

const NAMED: Record<string, [number, number, number]> = {
  black: [0, 0, 0],
  gray: [128, 128, 128],
  grey: [128, 128, 128],
  darkgray: [169, 169, 169],
  darkgrey: [169, 169, 169],
  silver: [192, 192, 192],
  lightgray: [211, 211, 211],
  lightgrey: [211, 211, 211],
  gainsboro: [220, 220, 220],
  whitesmoke: [245, 245, 245],
  white: [255, 255, 255],
};

function parseColor(raw: string): [number, number, number] | null {
  const v = raw.trim().toLowerCase();
  if (v in NAMED) return NAMED[v];
  const hex = /^#([0-9a-f]{3,8})$/.exec(v)?.[1];
  if (hex) {
    if (hex.length === 3 || hex.length === 4) {
      return [0, 1, 2].map((i) => parseInt(hex[i] + hex[i], 16)) as [
        number,
        number,
        number,
      ];
    }
    if (hex.length === 6 || hex.length === 8) {
      return [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16)) as [
        number,
        number,
        number,
      ];
    }
    return null;
  }
  // rgb(1, 2, 3), rgb(1 2 3 / .5) and the rgba() spellings.
  const m = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)/.exec(v);
  if (m) return [Number(m[1]), Number(m[2]), Number(m[3])];
  // oklch(70.4% 0.04 256.788): what Tailwind 4 writes for its palette.
  const ok = /^oklch\(\s*([\d.]+)(%?)\s+([\d.]+)(%?)\s+([\d.]+)(?:deg)?/.exec(
    v,
  );
  if (ok) {
    const l = Number(ok[1]) / (ok[2] ? 100 : 1);
    const c = Number(ok[3]) * (ok[4] ? 0.004 : 1);
    return oklchToRgb(l, c, Number(ok[5]));
  }
  // hsl(210, 20%, 60%) and hsl(210 20% 60%).
  const hs = /^hsla?\(\s*([\d.]+)(?:deg)?[\s,]+([\d.]+)%[\s,]+([\d.]+)%/.exec(
    v,
  );
  if (hs)
    return hslToRgb(Number(hs[1]), Number(hs[2]) / 100, Number(hs[3]) / 100);
  return null;
}

/** OKLCH to 8-bit sRGB (Björn Ottosson's matrices), clamped to the gamut. */
function oklchToRgb(
  l: number,
  c: number,
  hueDeg: number,
): [number, number, number] {
  const h = (hueDeg * Math.PI) / 180;
  const a = c * Math.cos(h);
  const b = c * Math.sin(h);
  const l_ = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m_ = (l - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s_ = (l - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const lin = [
    4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
    -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
    -0.0041960863 * l_ - 0.7034186147 * m_ + 1.707614701 * s_,
  ];
  const enc = (x: number) => {
    const y = Math.min(1, Math.max(0, x));
    return Math.round(
      255 * (y <= 0.0031308 ? 12.92 * y : 1.055 * y ** (1 / 2.4) - 0.055),
    );
  };
  return [enc(lin[0]), enc(lin[1]), enc(lin[2])];
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  const a = s * Math.min(l, 1 - l);
  const f = (n: number) => {
    const k = (n + h / 30) % 12;
    return Math.round(255 * (l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1))));
  };
  return [f(0), f(8), f(4)];
}

/** The luminance the Rust conversion thresholds on. */
export function luminance(rgb: [number, number, number]): number {
  return Math.round(0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2]);
}

/** A CSS font-size in px, or null when it is not an absolute length. */
function fontSizePx(raw: string): number | null {
  const m = /^([\d.]+)(px|pt|rem|em)$/.exec(raw.trim().toLowerCase());
  if (!m) return null;
  const n = Number(m[1]);
  if (!Number.isFinite(n) || n <= 0) return null;
  switch (m[2]) {
    case "px":
      return n;
    case "pt":
      return (n * 96) / 72;
    default:
      // rem and em against the 16 px default: close enough to warn on.
      return n * 16;
  }
}

interface Decls {
  color?: string;
  fontSize?: string;
  /** Custom properties (`--name`) the body sets. */
  vars: Record<string, string>;
}

/** `color`, `font-size` and `--custom` declarations of one rule body. */
function declarations(body: string): Decls {
  const out: Decls = { vars: {} };
  for (const part of body.split(";")) {
    const i = part.indexOf(":");
    if (i < 0) continue;
    const prop = part.slice(0, i).trim();
    const value = part
      .slice(i + 1)
      .replace(/!important/i, "")
      .trim();
    if (prop.startsWith("--")) out.vars[prop] = value;
    else if (prop.toLowerCase() === "color") out.color = value;
    else if (prop.toLowerCase() === "font-size") out.fontSize = value;
  }
  return out;
}

/** Substitute `var(--name, fallback)` from the document's custom properties. */
function resolveVars(
  value: string,
  vars: Record<string, string>,
  depth = 0,
): string {
  if (depth > 8 || !value.includes("var(")) return value;
  const out = value.replace(
    /var\(\s*(--[\w-]+)\s*(?:,\s*([^()]*))?\)/g,
    (_all, name: string, fallback?: string) => vars[name] ?? fallback ?? "",
  );
  return out === value ? value : resolveVars(out, vars, depth + 1);
}

/**
 * Check a rendered document against what a thermal head can draw at `dpi`
 * with the printer's conversion: text too small to stay open, and text
 * colours so light the conversion turns them white.
 *
 * Only declarations that apply to something in the document count — a rule
 * whose selector matches no element (a compiled-but-unused utility class)
 * is ignored — and white or near-white colours are read as reversed-out text,
 * not as a faint gray. The check is static: it reads `<style>` rules and
 * inline styles, not computed layout, so it can miss a size set by
 * inheritance. It errs towards silence.
 */
export function analyzeReadability(
  html: string,
  dpi: number,
  binarization: Binarization,
): ReadabilityReport {
  const report: ReadabilityReport = { smallText: null, faintColors: [] };
  if (typeof DOMParser === "undefined" || !html) return report;
  const doc = new DOMParser().parseFromString(html, "text/html");

  const found: Decls[] = [];
  const vars: Record<string, string> = {};
  const css = Array.from(doc.querySelectorAll("style"))
    .map((s) => s.textContent ?? "")
    .join("\n")
    // A comment can hold braces; strip them before the rule scan.
    .replace(/\/\*[\s\S]*?\*\//g, "");
  for (const m of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const selector = m[1].trim();
    // At-rule headers (`@media (…)`, `@font-face`) are not style rules.
    if (!selector || selector.startsWith("@")) continue;
    const d = declarations(m[2]);
    // Custom properties are collected from every rule: `:root` sets the
    // palette and type scale the utilities read back through var().
    Object.assign(vars, d.vars);
    if (!d.color && !d.fontSize) continue;
    let used = false;
    for (const one of selector.split(",")) {
      try {
        if (doc.querySelector(one.trim())) {
          used = true;
          break;
        }
      } catch {
        // A selector the parser rejects matches nothing we can check.
      }
    }
    if (used) found.push(d);
  }
  for (const el of Array.from(doc.querySelectorAll("[style]"))) {
    const d = declarations(el.getAttribute("style") ?? "");
    Object.assign(vars, d.vars);
    if (d.color || d.fontSize) found.push(d);
  }

  // Only elements that carry text can be unreadable; an empty block with a
  // small font-size says nothing. Approximated by "the document has text".
  const hasText = (doc.body?.textContent ?? "").trim().length > 0;
  if (!hasText) return report;

  const minPx = (MIN_TEXT_DOTS * 96) / dpi;
  let smallest: number | null = null;
  let smallCount = 0;
  const faint = new Map<string, FaintColor>();
  const faintFrom =
    binarization.mode === "dither"
      ? DITHER_FAINT_LUMINANCE
      : binarization.threshold;

  for (const d of found) {
    if (d.fontSize) {
      const px = fontSizePx(resolveVars(d.fontSize, vars));
      if (px !== null && px < minPx) {
        smallCount += 1;
        if (smallest === null || px < smallest) smallest = px;
      }
    }
    if (d.color) {
      const rgb = parseColor(resolveVars(d.color, vars));
      if (rgb) {
        const lum = luminance(rgb);
        if (lum >= faintFrom && lum < WHITE_LUMINANCE) {
          const key = d.color.trim().toLowerCase();
          if (!faint.has(key))
            faint.set(key, { color: d.color.trim(), luminance: lum });
        }
      }
    }
  }

  if (smallest !== null) {
    report.smallText = {
      px: Math.round(smallest * 10) / 10,
      dots: Math.round((smallest * dpi) / 96),
      count: smallCount,
    };
  }
  report.faintColors = [...faint.values()].sort(
    (a, b) => a.luminance - b.luminance,
  );
  return report;
}
