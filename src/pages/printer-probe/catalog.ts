/**
 * The printer probe's test catalog (developer tools).
 *
 * Each entry is one small job in one command language, built so a person
 * can tell from the paper which jobs the printer understood: every job
 * prints its own tag (T01, T02, …) as plain text in its own language, and
 * the image jobs add a small black box under it. The catalog only builds
 * bytes; sending and asking "did it print?" belong to the page.
 *
 * Nothing here is a claim that a printer supports a command. These are the
 * candidates worth trying when a printer takes text but not what the app
 * normally sends.
 */

export type ProbeLanguage = "escpos" | "zpl" | "tspl" | "cpcl";

export interface ProbePacing {
  chunkBytes: number;
  chunkPauseMs: number;
}

export interface ProbeTest {
  /** Stable id, also the tag printed on the paper. */
  id: string;
  /** Printed on the paper so a result can be matched to its job. */
  tag: string;
  language: ProbeLanguage;
  label: string;
  description: string;
  /** Slower-than-default pacing for this job only. */
  pacing?: ProbePacing;
  bytes: () => Uint8Array;
}

const enc = new TextEncoder();

function concat(...parts: (Uint8Array | number[])[]): Uint8Array {
  const total = parts.reduce((n, p) => n + p.length, 0);
  const out = new Uint8Array(total);
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

const text = (s: string) => enc.encode(s);

/** A solid black block: `widthBytes` × 8 dots wide, `rows` tall. */
function solid(widthBytes: number, rows: number): Uint8Array {
  return new Uint8Array(widthBytes * rows).fill(0xff);
}

/** A hollow frame, so a partly-printed image is visibly wrong. */
function frame(widthBytes: number, rows: number): Uint8Array {
  const out = new Uint8Array(widthBytes * rows);
  for (let y = 0; y < rows; y++) {
    const edgeRow = y < 2 || y >= rows - 2;
    for (let x = 0; x < widthBytes; x++) {
      let v = edgeRow ? 0xff : 0x00;
      if (!edgeRow && x === 0) v = 0xc0;
      if (!edgeRow && x === widthBytes - 1) v = 0x03;
      out[y * widthBytes + x] = v;
    }
  }
  return out;
}

const ESC = 0x1b;
const GS = 0x1d;

/** ESC/POS tag line: init, the tag, a feed. */
const escTag = (tag: string) => concat([ESC, 0x40], text(`${tag}\n`));

// 64 dots wide, 24 rows tall: small enough for any buffer, big enough to see.
const IMG_W_BYTES = 8;
const IMG_ROWS = 24;
const IMG_COLS = IMG_W_BYTES * 8;

function gsV0(widthBytes: number, rows: number, data: Uint8Array): Uint8Array {
  return concat(
    [
      GS,
      0x76,
      0x30,
      0x00,
      widthBytes & 0xff,
      widthBytes >> 8,
      rows & 0xff,
      rows >> 8,
    ],
    data,
  );
}

/** ESC * bit-image strips: `mode` 0 = 8-dot, 33 = 24-dot double density. */
function escStar(mode: 0 | 33): Uint8Array {
  const bytesPerCol = mode === 33 ? 3 : 1;
  const strips = mode === 33 ? 1 : IMG_ROWS / 8;
  const parts: (Uint8Array | number[])[] = [
    // Line spacing = strip height, so strips stack without gaps.
    [ESC, 0x33, mode === 33 ? 24 : 8],
  ];
  for (let i = 0; i < strips; i++) {
    parts.push(
      [ESC, 0x2a, mode, IMG_COLS & 0xff, IMG_COLS >> 8],
      new Uint8Array(IMG_COLS * bytesPerCol).fill(0xff),
      [0x0a],
    );
  }
  parts.push([ESC, 0x32]); // back to default line spacing
  return concat(...parts);
}

/** GS ( L: store the bitmap in the print buffer, then print the buffer. */
function gsParenL(data: Uint8Array): Uint8Array {
  // m fn a bx by c xL xH yL yH + data
  const p = 1 + 1 + 1 + 1 + 1 + 1 + 2 + 2 + data.length;
  return concat(
    [
      GS,
      0x28,
      0x4c,
      p & 0xff,
      p >> 8,
      0x30,
      0x70,
      0x30,
      0x01,
      0x01,
      0x31,
      IMG_COLS & 0xff,
      IMG_COLS >> 8,
      IMG_ROWS & 0xff,
      IMG_ROWS >> 8,
    ],
    data,
    [GS, 0x28, 0x4c, 0x02, 0x00, 0x30, 0x32],
  );
}

const SLOW: ProbePacing = { chunkBytes: 64, chunkPauseMs: 120 };

const defs: Omit<ProbeTest, "id" | "tag">[] = [
  // ----------------------------------------------------------- ESC/POS --
  {
    language: "escpos",
    label: "Text only",
    description:
      "Plain text and a feed. The baseline: this one already prints on most printers.",
    bytes: () => concat(escTag("TAG"), [0x0a, 0x0a]),
  },
  {
    language: "escpos",
    label: "Image: GS v 0 (what the app sends)",
    description:
      "A 64×24 framed box with the raster command the app uses today.",
    bytes: () =>
      concat(
        escTag("TAG"),
        gsV0(IMG_W_BYTES, IMG_ROWS, frame(IMG_W_BYTES, IMG_ROWS)),
        [0x0a, 0x0a],
      ),
  },
  {
    language: "escpos",
    label: "Image: GS v 0, tiny 8×8",
    description: "The same command with the smallest possible bitmap.",
    bytes: () => concat(escTag("TAG"), gsV0(1, 8, solid(1, 8)), [0x0a, 0x0a]),
  },
  {
    language: "escpos",
    label: "Image: GS v 0, slow pacing",
    description:
      "The app's command sent in 64-byte chunks with a 120 ms pause, in case the printer drops bytes.",
    pacing: SLOW,
    bytes: () =>
      concat(
        escTag("TAG"),
        gsV0(IMG_W_BYTES, IMG_ROWS, frame(IMG_W_BYTES, IMG_ROWS)),
        [0x0a, 0x0a],
      ),
  },
  {
    language: "escpos",
    label: "Image: ESC * 8-dot",
    description: "The older column-based bit image, three 8-dot strips.",
    bytes: () => concat(escTag("TAG"), escStar(0), [0x0a, 0x0a]),
  },
  {
    language: "escpos",
    label: "Image: ESC * 24-dot",
    description: "Column bit image in 24-dot double density, one strip.",
    bytes: () => concat(escTag("TAG"), escStar(33), [0x0a, 0x0a]),
  },
  {
    language: "escpos",
    label: "Image: GS ( L",
    description:
      "Store the bitmap in the print buffer, then print it. Newer Epson-style command.",
    bytes: () =>
      concat(
        escTag("TAG"),
        gsParenL(frame(IMG_W_BYTES, IMG_ROWS)),
        [0x0a, 0x0a],
      ),
  },
  // --------------------------------------------------------------- ZPL --
  {
    language: "zpl",
    label: "Text, newlines",
    description:
      "What the app's ZPL text test sends: real newline bytes between commands.",
    bytes: () => text("^XA\n^FO50,50^A0N,40,40\n^FDTAG^FS\n^XZ\n"),
  },
  {
    language: "zpl",
    label: "Text, one line",
    description:
      "The same label with no newline bytes at all (some printers feed blank lines on them).",
    bytes: () => text("^XA^FO50,50^A0N,40,40^FDTAG^FS^XZ"),
  },
  {
    language: "zpl",
    label: "Text and box, with size",
    description:
      "Sets the width and length first, then prints the tag and a box.",
    bytes: () =>
      text(
        "^XA^PW384^LL200^FO20,20^A0N,40,40^FDTAG^FS^FO20,80^GB300,40,4^FS^XZ",
      ),
  },
  // -------------------------------------------------------------- TSPL --
  {
    language: "tspl",
    label: "Text",
    description: "What the app's TSPL text test sends, on a 48×30 mm label.",
    bytes: () =>
      text(
        'SIZE 48 mm,30 mm\r\nGAP 2 mm,0 mm\r\nDIRECTION 1\r\nCLS\r\nTEXT 10,10,"2",0,1,1,"TAG"\r\nPRINT 1\r\n',
      ),
  },
  {
    language: "tspl",
    label: "Text and bar, no gap",
    description: "Continuous media (no gap sensing), with a bar under the tag.",
    bytes: () =>
      text(
        'SIZE 48 mm,30 mm\r\nGAP 0 mm,0 mm\r\nCLS\r\nTEXT 10,10,"2",0,1,1,"TAG"\r\nBAR 10,60,200,4\r\nPRINT 1,1\r\n',
      ),
  },
  // -------------------------------------------------------------- CPCL --
  {
    language: "cpcl",
    label: "Text",
    description: "A 210-dot-tall CPCL label with the tag.",
    bytes: () => text("! 0 200 200 210 1\r\nTEXT 4 0 20 20 TAG\r\nPRINT\r\n"),
  },
  {
    language: "cpcl",
    label: "Text and line",
    description: "The tag plus a thick line under it.",
    bytes: () =>
      text(
        "! 0 200 200 210 1\r\nTEXT 4 0 20 20 TAG\r\nLINE 20 90 300 90 4\r\nPRINT\r\n",
      ),
  },
];

const TAG_PLACEHOLDER = new TextEncoder().encode("TAG");

/** Swap the TAG placeholder for the real tag, byte for byte. */
function withTag(build: () => Uint8Array, tag: string): () => Uint8Array {
  return () => {
    const src = build();
    const tagBytes = enc.encode(tag);
    const out: number[] = [];
    for (let i = 0; i < src.length; ) {
      if (
        i + TAG_PLACEHOLDER.length <= src.length &&
        TAG_PLACEHOLDER.every((b, k) => src[i + k] === b)
      ) {
        out.push(...tagBytes);
        i += TAG_PLACEHOLDER.length;
      } else {
        out.push(src[i]);
        i += 1;
      }
    }
    return Uint8Array.from(out);
  };
}

export const PROBE_TESTS: ProbeTest[] = defs.map((d, i) => {
  const tag = `T${String(i + 1).padStart(2, "0")}`;
  return { ...d, id: tag.toLowerCase(), tag, bytes: withTag(d.bytes, tag) };
});

export const PROBE_LANGUAGES: { id: ProbeLanguage; label: string }[] = [
  { id: "escpos", label: "ESC/POS" },
  { id: "zpl", label: "ZPL" },
  { id: "tspl", label: "TSPL" },
  { id: "cpcl", label: "CPCL" },
];

export type ProbeOutcome =
  | "printed"
  | "nothing"
  | "printer_error"
  | "send_error"
  | "skipped";

export interface ProbeResult {
  id: string;
  outcome: ProbeOutcome;
  /** The send error, for `send_error`. */
  detail?: string;
}

/** A plain-text summary a person can paste into a bug report. */
export function summarize(
  results: ProbeResult[],
  printerName: string,
  printerLanguage: string,
): string {
  const byId = new Map(PROBE_TESTS.map((t) => [t.id, t]));
  const lines = [
    `Printer probe: ${printerName} (row language: ${printerLanguage})`,
  ];
  for (const r of results) {
    const t = byId.get(r.id);
    if (!t) continue;
    const lang = PROBE_LANGUAGES.find((l) => l.id === t.language)?.label;
    lines.push(
      `${t.tag} ${lang} / ${t.label}: ${r.outcome}${r.detail ? ` (${r.detail})` : ""}`,
    );
  }
  const worked = results.filter((r) => r.outcome === "printed");
  lines.push(
    worked.length
      ? `Worked: ${worked.map((r) => byId.get(r.id)?.tag).join(", ")}`
      : "Nothing printed.",
  );
  return lines.join("\n");
}
