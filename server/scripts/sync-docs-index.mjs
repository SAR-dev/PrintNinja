#!/usr/bin/env node
// VitePress serves docs/index.md as /docs/, but the repo-facing index is
// docs/README.md. Keep one source of truth: copy it before every build.
import { copyFileSync, existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const docs = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "docs");
const source = join(docs, "README.md");
const target = join(docs, "index.md");
if (!existsSync(source)) {
  console.error(`missing ${source}`);
  process.exit(1);
}
copyFileSync(source, target);
console.log("docs/index.md: refreshed from README.md");
