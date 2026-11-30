/**
 * "Render documents on this phone" (Android), phone-side setting.
 *
 * Off (the default), a document template (HTML → PDF) is rendered by a
 * paired PC, like every PDF job from a phone. On, the phone renders it with
 * its own system WebView and never asks a PC. Thermal printers are not
 * affected: they already render on the phone.
 *
 * The flag lives in the Rust settings table (with the localStorage mirror
 * that `readSetting`/`writeSetting` keep), next to `print_via_pc`. The
 * backend reads the same key in `commands/print.rs`
 * (`RENDER_DOCS_ON_PHONE_KEY`).
 */
import { readSetting, writeSetting } from "@/lib/settings";

export const RENDER_DOCS_ON_PHONE_KEY = "render_docs_on_phone";

export async function isRenderDocsOnPhone(): Promise<boolean> {
  return (await readSetting(RENDER_DOCS_ON_PHONE_KEY)) === "true";
}

export async function setRenderDocsOnPhone(on: boolean): Promise<void> {
  await writeSetting(RENDER_DOCS_ON_PHONE_KEY, on ? "true" : "false");
}
