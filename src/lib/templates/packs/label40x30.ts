// A starter for small thermal labels. Everything is solid black on white and
// no text is smaller than 9 CSS px, so it survives a 1-bit conversion at
// 203 dpi (see lib/render/readability.ts for the limits it is checked against).
export const LABEL_40X30_HTML = `<!DOCTYPE html>
<html>
<head><meta charset="UTF-8"></head>
<body class="p-1.5 font-sans text-black bg-white">
  <div class="h-full flex flex-col justify-between">
    <div class="flex justify-between items-start gap-1">
      <p class="text-[11px] font-bold leading-tight">{{product.name}}</p>
      <p class="text-base font-black leading-none shrink-0">{{currency product.price}}</p>
    </div>
    <p class="text-[9px] font-mono leading-tight">{{product.variant}}</p>
    <div class="text-center">
      {{barcode "code128" product.sku width=34 text=false}}
      <p class="font-mono text-[9px] tracking-wider leading-tight">{{product.sku}}</p>
    </div>
  </div>
</body>
</html>`;

export const LABEL_40X30_CSS = `@page { margin: 0; }
* { box-sizing: border-box; }
body { margin: 0; -webkit-print-color-adjust: exact; print-color-adjust: exact; }`;

export function label40x30Readme(name: string): string {
  return [
    `# ${name}`,
    "",
    "A 40 × 30 mm product label for thermal label printers: name, price, variant and a Code 128 barcode with the SKU under it.",
    "",
    "## What it prints",
    "",
    "- The product name and its price on the first line.",
    "- The variant (size, colour, weight) in small monospace type.",
    "- The SKU as a Code 128 barcode with the number printed below it.",
    "",
    "## Data contract",
    "",
    "Send JSON shaped like this. Every key is read as text; `product.price` is a number.",
    "",
    "```json",
    "{",
    '  "product": {',
    '    "name": "Green Tea",',
    '    "price": 3.5,',
    '    "variant": "Medium · 250 g",',
    '    "sku": "GT-250-M"',
    "  }",
    "}",
    "```",
    "",
    "## Placeholders",
    "",
    "| Placeholder | Prints |",
    "| --- | --- |",
    "| `{{product.name}}` | Product name, bold |",
    "| `{{product.price}}` | Price, formatted with `currency` |",
    "| `{{product.variant}}` | Variant line |",
    '| `{{barcode "code128" product.sku}}` | The SKU barcode |',
    "| `{{product.sku}}` | The SKU under the barcode |",
    "",
    "## Printer requirements",
    "",
    "- Paper: 40 × 30 mm label, landscape",
    "- Language: any thermal label language (ZPL, TSPL, CPCL, ESC/POS) or PDF",
    "- Margins: none. The template sets `@page { margin: 0 }`",
    "- Colour: black and white only. Light grays disappear on a thermal head, so keep text solid black",
    "- Keep every line at 9 px or larger; smaller type fills in at 203 dpi",
    "",
    "## Changelog",
    "",
    "- v1 — initial version",
    "",
  ].join("\n");
}

export const LABEL_40X30_MOCK_DATA = {
  product: {
    name: "Green Tea",
    price: 3.5,
    variant: "Medium · 250 g",
    sku: "GT-250-M",
  },
};

export const LABEL_40X30_PACK = {
  id: "label40x30",
  name: "Product Label 40×30",
  description: "40×30 mm thermal label with price and barcode",
  page_w_mm: 40,
  page_h_mm: 30,
  html: LABEL_40X30_HTML,
  css: LABEL_40X30_CSS,
  readme: label40x30Readme,
  mockData: LABEL_40X30_MOCK_DATA,
} as const;
