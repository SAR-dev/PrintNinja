import { describe, expect, it } from "vitest";
import {
  PROBE_LANGUAGES,
  PROBE_TESTS,
  summarize,
} from "@/pages/printer-probe/catalog";

const hex = (b: Uint8Array) =>
  Array.from(b, (x) => x.toString(16).padStart(2, "0")).join(" ");
const find = (label: string) => {
  const t = PROBE_TESTS.find((x) => x.label.includes(label));
  if (!t) throw new Error(`no test ${label}`);
  return t;
};

describe("printer probe catalog", () => {
  it("gives every test a unique id and a T01-style tag", () => {
    expect(new Set(PROBE_TESTS.map((t) => t.id)).size).toBe(PROBE_TESTS.length);
    for (const t of PROBE_TESTS) expect(t.tag).toMatch(/^T\d{2}$/);
  });

  it("covers every language", () => {
    for (const l of PROBE_LANGUAGES)
      expect(PROBE_TESTS.some((t) => t.language === l.id)).toBe(true);
  });

  it("prints each test's own tag, and no placeholder is left behind", () => {
    for (const t of PROBE_TESTS) {
      const s = new TextDecoder("latin1").decode(t.bytes());
      expect(s).toContain(t.tag);
      expect(s).not.toContain("TAG");
    }
  });

  it("starts every ESC/POS test with the init command", () => {
    for (const t of PROBE_TESTS.filter((x) => x.language === "escpos"))
      expect(hex(t.bytes()).startsWith("1b 40")).toBe(true);
  });

  it("sends GS v 0 with a header that matches its data", () => {
    const b = find("what the app sends").bytes();
    const i = b.findIndex(
      (_, k) => b[k] === 0x1d && b[k + 1] === 0x76 && b[k + 2] === 0x30,
    );
    expect(i).toBeGreaterThan(0);
    const wb = b[i + 4] + (b[i + 5] << 8);
    const rows = b[i + 6] + (b[i + 7] << 8);
    expect(wb).toBe(8);
    expect(rows).toBe(24);
    // header (8) + data (8 * 24) + the two trailing feeds
    expect(b.length - (i + 8)).toBe(8 * 24 + 2);
  });

  it("declares the right length in the GS ( L store command", () => {
    const b = find("GS ( L").bytes();
    const i = b.findIndex(
      (_, k) => b[k] === 0x1d && b[k + 1] === 0x28 && b[k + 2] === 0x4c,
    );
    const p = b[i + 3] + (b[i + 4] << 8);
    // the store command spans header (5) + p bytes, then the print command follows
    const printAt = i + 5 + p;
    expect(hex(b.slice(printAt, printAt + 7))).toBe("1d 28 4c 02 00 30 32");
  });

  it("uses ESC * with matching column counts", () => {
    const eight = find("ESC * 8-dot").bytes();
    const i8 = eight.findIndex(
      (_, k) => eight[k] === 0x1b && eight[k + 1] === 0x2a,
    );
    expect(Array.from(eight.slice(i8, i8 + 5))).toEqual([0x1b, 0x2a, 0, 64, 0]);
    const dbl = find("ESC * 24-dot").bytes();
    const i24 = dbl.findIndex((_, k) => dbl[k] === 0x1b && dbl[k + 1] === 0x2a);
    expect(Array.from(dbl.slice(i24, i24 + 5))).toEqual([
      0x1b, 0x2a, 33, 64, 0,
    ]);
  });

  it("keeps the ZPL one-line test free of newline bytes", () => {
    const s = new TextDecoder().decode(find("one line").bytes());
    expect(s).not.toMatch(/[\r\n]/);
    expect(s.startsWith("^XA")).toBe(true);
    expect(s.endsWith("^XZ")).toBe(true);
  });

  it("uses CRLF line ends for TSPL and CPCL", () => {
    for (const t of PROBE_TESTS.filter(
      (x) => x.language === "tspl" || x.language === "cpcl",
    ))
      expect(new TextDecoder().decode(t.bytes())).toMatch(/\r\n$/);
  });

  it("only the slow-pacing test overrides pacing", () => {
    const slow = PROBE_TESTS.filter((t) => t.pacing);
    expect(slow).toHaveLength(1);
    expect(slow[0].label).toMatch(/slow/i);
  });

  it("summarizes which tests printed", () => {
    const [a, b] = PROBE_TESTS;
    const s = summarize(
      [
        { id: a.id, outcome: "printed" },
        { id: b.id, outcome: "nothing" },
      ],
      "B-FP2D",
      "escpos",
    );
    expect(s).toContain("B-FP2D");
    expect(s).toContain(`Worked: ${a.tag}`);
    expect(summarize([{ id: a.id, outcome: "nothing" }], "P", "zpl")).toContain(
      "Nothing printed.",
    );
  });
});
