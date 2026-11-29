#!/usr/bin/env node
// Produce a monochrome copy of the app's real icon for the share-service
// site. The artwork stays identical; only the fill colours are desaturated
// so the landing page, demo, docs and favicon are strictly grey-scale.
//
//   node scripts/make-mono-icon.mjs   (from server/)
//
// The source SVG is copied into server/public/ next to the pages that use
// it, so this works in local dev, on Vercel and inside the Docker image.

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const publicDir = join(dirname(fileURLToPath(import.meta.url)), "..", "public");
const source = join(publicDir, "app-icon.svg");
const target = join(publicDir, "app-icon-mono.svg");

function grey(hex) {
  let r;
  let g;
  let b;
  if (hex.length === 4) {
    r = Number.parseInt(hex[1] + hex[1], 16);
    g = Number.parseInt(hex[2] + hex[2], 16);
    b = Number.parseInt(hex[3] + hex[3], 16);
  } else {
    r = Number.parseInt(hex.slice(1, 3), 16);
    g = Number.parseInt(hex.slice(3, 5), 16);
    b = Number.parseInt(hex.slice(5, 7), 16);
  }
  const value = Math.round(0.2126 * r + 0.7152 * g + 0.0722 * b);
  return `#${value.toString(16).padStart(2, "0").repeat(3)}`;
}

const svg = readFileSync(source, "utf8").replace(
  /#([0-9a-fA-F]{3}|[0-9a-fA-F]{6})\b/g,
  (match, hex) => grey(`#${hex}`),
);

writeFileSync(target, svg);
console.log(`${target}: wrote monochrome icon`);
