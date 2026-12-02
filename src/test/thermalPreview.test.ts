import { describe, expect, it } from "vitest";
import {
  DEFAULT_BINARIZATION,
  MAX_SHEETS_PER_JOB,
  analyzeReadability,
  dotsForMm,
  hasReadabilityIssues,
  luminance,
  maxSheetsPerJob,
  readBinarization,
} from "@/lib/render/thermalPreview";
import { PACKS } from "@/lib/templates/packs";
import { compileTemplateCss } from "@/lib/templates/compileTemplateCss";

const THRESHOLD = { mode: "threshold", threshold: 128 } as const;
const DITHER = { mode: "dither", threshold: 128 } as const;

function page(css: string, body: string): string {
  return `<!DOCTYPE html><html><head><style>${css}</style></head><body>${body}</body></html>`;
}

describe("sheet limits", () => {
  it("matches the Rust capture limit on a tall label", () => {
    // 100 x 150 mm at 203 dpi: about 13 sheets (render::raster tests).
    expect(maxSheetsPerJob(150, 203)).toBe(13);
  });

  it("is limited by the capture surface on a 30 mm label", () => {
    // 240 dots high: 16,000 / 240 = 66 sheets, well under the 200 cap.
    expect(maxSheetsPerJob(30, 203)).toBe(66);
  });

  it("is capped at 200 sheets on a very short one", () => {
    expect(maxSheetsPerJob(5, 203)).toBe(MAX_SHEETS_PER_JOB);
  });

  it("converts length to dots like dots_for_mm", () => {
    expect(dotsForMm(25.4, 203)).toBe(203);
    expect(dotsForMm(0, 203)).toBe(1);
  });
});

describe("readBinarization", () => {
  it("defaults when nothing is stored", () => {
    expect(readBinarization(null)).toEqual(DEFAULT_BINARIZATION);
    expect(readBinarization("")).toEqual(DEFAULT_BINARIZATION);
    expect(readBinarization("{}")).toEqual(DEFAULT_BINARIZATION);
  });

  it("reads a stored mode and threshold", () => {
    expect(
      readBinarization('{"binarization":{"mode":"dither","threshold":90}}'),
    ).toEqual({ mode: "dither", threshold: 90 });
  });

  it("treats malformed or out-of-range values as the default", () => {
    expect(readBinarization("not json")).toEqual(DEFAULT_BINARIZATION);
    expect(
      readBinarization('{"binarization":{"mode":"x","threshold":300}}'),
    ).toEqual(DEFAULT_BINARIZATION);
    expect(
      readBinarization('{"binarization":{"threshold":12.5}}').threshold,
    ).toBe(128);
  });
});

describe("luminance", () => {
  it("uses the Rust weights", () => {
    expect(luminance([0, 0, 0])).toBe(0);
    expect(luminance([255, 255, 255])).toBe(255);
    expect(luminance([148, 163, 184])).toBe(161); // slate-400
  });

  it("reads Tailwind 4's oklch palette through var()", () => {
    // slate-400 is #94a3b8, luminance 161; allow a point of rounding.
    const html = page(
      ":root{--c:oklch(70.4% 0.04 256.788)}.g{color:var(--c)}",
      '<p class="g">Hi</p>',
    );
    const [f] = analyzeReadability(html, 203, THRESHOLD).faintColors;
    expect(Math.abs(f.luminance - 161)).toBeLessThanOrEqual(2);
  });

  it("uses a var() fallback when the property is not set", () => {
    const html = page(".g{color:var(--nope,#bbb)}", '<p class="g">Hi</p>');
    expect(analyzeReadability(html, 203, THRESHOLD).faintColors.length).toBe(1);
  });

  it("resolves a font size set through a custom property", () => {
    const html = page(
      ":root{--text-xs:0.3rem}.t{font-size:var(--text-xs)}",
      '<p class="t">Hi</p>',
    );
    expect(analyzeReadability(html, 203, THRESHOLD).smallText?.px).toBe(4.8);
  });

  it("reads hsl()", () => {
    const html = page(".g{color:hsl(0 0% 75%)}", '<p class="g">Hi</p>');
    expect(analyzeReadability(html, 203, THRESHOLD).faintColors.length).toBe(1);
  });
});

describe("analyzeReadability", () => {
  it("reports nothing for solid black text at a readable size", () => {
    const html = page(".t{font-size:12px;color:#000}", '<p class="t">Hi</p>');
    const r = analyzeReadability(html, 203, THRESHOLD);
    expect(hasReadabilityIssues(r)).toBe(false);
  });

  it("flags text smaller than the dot floor", () => {
    const html = page(".t{font-size:6px}", '<p class="t">Hi</p>');
    const r = analyzeReadability(html, 203, THRESHOLD);
    expect(r.smallText).toEqual({ px: 6, dots: 13, count: 1 });
  });

  it("converts pt and rem to px", () => {
    const pt = analyzeReadability(
      page(".t{font-size:4pt}", '<p class="t">Hi</p>'),
      203,
      THRESHOLD,
    );
    expect(pt.smallText?.px).toBe(5.3);
    const rem = analyzeReadability(
      page(".t{font-size:.4rem}", '<p class="t">Hi</p>'),
      203,
      THRESHOLD,
    );
    expect(rem.smallText?.px).toBe(6.4);
  });

  it("allows smaller text at a higher resolution only in dots, not px", () => {
    // The same 8 px is 17 dots at 203 dpi but 25 dots at 300 dpi.
    const html = page(".t{font-size:8px}", '<p class="t">Hi</p>');
    expect(analyzeReadability(html, 203, THRESHOLD).smallText).not.toBeNull();
    expect(analyzeReadability(html, 300, THRESHOLD).smallText).toBeNull();
  });

  it("flags a gray the threshold turns white", () => {
    const html = page(".g{color:#94a3b8}", '<p class="g">Hi</p>');
    const r = analyzeReadability(html, 203, THRESHOLD);
    expect(r.faintColors).toEqual([{ color: "#94a3b8", luminance: 161 }]);
  });

  it("follows the printer's threshold", () => {
    const html = page(".g{color:#808080}", '<p class="g">Hi</p>');
    // 128 is not darker than 128: it vanishes. Raise the threshold and it prints.
    expect(analyzeReadability(html, 203, THRESHOLD).faintColors.length).toBe(1);
    expect(
      analyzeReadability(html, 203, { mode: "threshold", threshold: 160 })
        .faintColors,
    ).toEqual([]);
  });

  it("uses a fixed faintness floor for dither mode", () => {
    const mid = page(".g{color:#808080}", '<p class="g">Hi</p>');
    expect(analyzeReadability(mid, 203, DITHER).faintColors).toEqual([]);
    const light = page(".g{color:#d0d0d0}", '<p class="g">Hi</p>');
    expect(analyzeReadability(light, 203, DITHER).faintColors.length).toBe(1);
  });

  it("reads rgb() in comma and space syntax", () => {
    const html = page(
      ".a{color:rgb(200,200,200)}.b{color:rgb(190 190 190 / .5)}",
      '<p class="a">A</p><p class="b">B</p>',
    );
    expect(analyzeReadability(html, 203, THRESHOLD).faintColors.length).toBe(2);
  });

  it("treats white as reversed-out text, not a faint gray", () => {
    const html = page(".w{color:#fff;background:#000}", '<p class="w">Hi</p>');
    expect(analyzeReadability(html, 203, THRESHOLD).faintColors).toEqual([]);
  });

  it("ignores rules that match nothing in the document", () => {
    const html = page(".unused{font-size:4px;color:#ccc}", "<p>Hi</p>");
    expect(hasReadabilityIssues(analyzeReadability(html, 203, THRESHOLD))).toBe(
      false,
    );
  });

  it("reads inline styles", () => {
    const html = page("", '<p style="font-size:5px;color:#bbb">Hi</p>');
    const r = analyzeReadability(html, 203, THRESHOLD);
    expect(r.smallText?.px).toBe(5);
    expect(r.faintColors.length).toBe(1);
  });

  it("ignores rules inside at-rules' headers but reads their bodies", () => {
    const html = page("@media print{.g{color:#bbb}}", '<p class="g">Hi</p>');
    expect(analyzeReadability(html, 203, THRESHOLD).faintColors.length).toBe(1);
  });

  it("says nothing about a document without text", () => {
    const html = page(".g{color:#bbb;font-size:3px}", '<div class="g"></div>');
    expect(hasReadabilityIssues(analyzeReadability(html, 203, THRESHOLD))).toBe(
      false,
    );
  });

  it("survives empty and garbled input", () => {
    expect(hasReadabilityIssues(analyzeReadability("", 203, THRESHOLD))).toBe(
      false,
    );
    expect(
      hasReadabilityIssues(
        analyzeReadability("<style>{{{ ;;; </style><p>x", 203, THRESHOLD),
      ),
    ).toBe(false);
  });
});

describe("shipped packs on a thermal head", () => {
  async function compiled(id: string) {
    const pack = PACKS.find((p) => p.id === id)!;
    const { css } = await compileTemplateCss(pack.html);
    return `<style>${css}</style>${pack.html}`;
  }

  it("the thermal starter packs read clean at 203 dpi", async () => {
    for (const id of ["label40x30", "receipt58"]) {
      const r = analyzeReadability(await compiled(id), 203, THRESHOLD);
      expect(r, id).toEqual({ smallText: null, faintColors: [] });
    }
  });

  it("the 80 mm receipt's light gray footer is caught", async () => {
    const r = analyzeReadability(await compiled("receipt"), 203, THRESHOLD);
    expect(r.faintColors.length).toBeGreaterThan(0);
  });
});
