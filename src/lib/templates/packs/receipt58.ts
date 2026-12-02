// A starter for 58 mm thermal receipts. Solid black type only, nothing under
// 9 CSS px, and dotted rules instead of light gray ones, so it prints as
// drawn after the 1-bit conversion (203 dpi, 384 dots across).
export const RECEIPT_58_HTML = `<!DOCTYPE html>
<html>
<head><meta charset="UTF-8"></head>
<body class="p-2 text-[11px] font-mono text-black bg-white">
  <div class="text-center border-b border-dashed border-black pb-2 mb-2">
    <p class="text-sm font-bold uppercase">{{store.name}}</p>
    <p class="text-[10px]">{{store.address}}</p>
  </div>

  <div class="flex justify-between text-[10px] mb-2">
    <span>#{{order.id}}</span>
    <span>{{order.date}}</span>
  </div>

  <div class="mb-2">
    {{#each order.items}}
    <div class="flex justify-between gap-2 py-0.5">
      <span>{{qty}}× {{name}}</span>
      <span class="shrink-0">{{currency total}}</span>
    </div>
    {{/each}}
  </div>

  <div class="border-t border-black pt-1 space-y-0.5">
    <div class="flex justify-between">
      <span>Subtotal</span>
      <span>{{currency order.subtotal}}</span>
    </div>
    <div class="flex justify-between">
      <span>Tax</span>
      <span>{{currency order.tax}}</span>
    </div>
    <div class="flex justify-between text-sm font-bold">
      <span>Total</span>
      <span>{{currency order.total}}</span>
    </div>
  </div>

  <p class="text-center text-[10px] mt-2">{{order.payment.method}}</p>
  <p class="text-center text-[10px] mt-1">Thank you!</p>
</body>
</html>`;

export const RECEIPT_58_CSS = `@page { margin: 0; }
* { box-sizing: border-box; }
body { margin: 0; -webkit-print-color-adjust: exact; print-color-adjust: exact; }`;

export function receipt58Readme(name: string): string {
  return [
    `# ${name}`,
    "",
    "A compact receipt for 58 mm thermal printers: store header, one line per item, totals and the payment method.",
    "",
    "## What it prints",
    "",
    "- The store name and address, centred, over a dashed rule.",
    "- The order number and date.",
    "- One line per item: quantity, name and line total.",
    "- Subtotal, tax and a bold total.",
    "- The payment method and a thank-you line.",
    "",
    "## Data contract",
    "",
    "Send JSON shaped like this. Every key is read as text; `order.items` is a list.",
    "",
    "```json",
    "{",
    '  "store": { "name": "PrintNinja Cafe", "address": "123 Main Street" },',
    '  "order": {',
    '    "id": "1042",',
    '    "date": "Oct 17, 2026",',
    '    "items": [',
    '      { "name": "Green Tea", "qty": 2, "total": 7.0 },',
    '      { "name": "Latte", "qty": 1, "total": 4.5 }',
    "    ],",
    '    "subtotal": 11.5,',
    '    "tax": 1.15,',
    '    "total": 12.65,',
    '    "payment": { "method": "Credit Card" }',
    "  }",
    "}",
    "```",
    "",
    "## Placeholders",
    "",
    "| Placeholder | Prints |",
    "| --- | --- |",
    "| `{{store.name}}`, `{{store.address}}` | The header |",
    "| `{{order.id}}`, `{{order.date}}` | The order line |",
    "| `{{#each order.items}}` with `{{qty}}`, `{{name}}` and `{{total}}` | One line per item |",
    "| `{{order.subtotal}}`, `{{order.tax}}`, `{{order.total}}` | The totals |",
    "| `{{order.payment.method}}` | The payment line |",
    "",
    "## Printer requirements",
    "",
    "- Paper: 58 mm roll (384 printable dots at 203 dpi), 100 mm per sheet",
    "- Language: ESC/POS on a receipt printer, or PDF",
    "- A receipt longer than one sheet prints as further sheets, each followed by a cut",
    "- Margins: none. The template sets `@page { margin: 0 }`",
    "- Colour: black and white only. Keep text solid black; light grays disappear on a thermal head",
    "",
    "## Changelog",
    "",
    "- v1 — initial version",
    "",
  ].join("\n");
}

export const RECEIPT_58_MOCK_DATA = {
  store: {
    name: "PrintNinja Cafe",
    address: "123 Main Street",
  },
  order: {
    id: "1042",
    date: "Oct 17, 2026",
    items: [
      { name: "Green Tea", qty: 2, total: 7.0 },
      { name: "Latte", qty: 1, total: 4.5 },
      { name: "Croissant", qty: 1, total: 3.0 },
    ],
    subtotal: 14.5,
    tax: 1.45,
    total: 15.95,
    payment: { method: "Credit Card" },
  },
};

export const RECEIPT_58_PACK = {
  id: "receipt58",
  name: "Receipt 58 mm",
  description: "Compact 58 mm receipt for thermal printers",
  page_w_mm: 58,
  page_h_mm: 100,
  html: RECEIPT_58_HTML,
  css: RECEIPT_58_CSS,
  readme: receipt58Readme,
  mockData: RECEIPT_58_MOCK_DATA,
} as const;
