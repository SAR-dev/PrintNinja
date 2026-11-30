import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import "@/lib/i18n";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...a: unknown[]) => invoke(...a),
}));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

import { RenderDocsOnPhoneCard } from "@/components/RenderDocsOnPhoneCard";
import {
  isRenderDocsOnPhone,
  RENDER_DOCS_ON_PHONE_KEY,
} from "@/lib/renderDocsOnPhone";

function settingsBackend(flags: Record<string, string> = {}) {
  invoke.mockImplementation(async (cmd: string, args?: any) => {
    if (cmd === "get_setting") return flags[args?.key] ?? null;
    if (cmd === "set_setting") return null;
    return null;
  });
}

function setUserAgent(ua: string) {
  Object.defineProperty(window.navigator, "userAgent", {
    value: ua,
    configurable: true,
  });
}

beforeEach(() => {
  invoke.mockReset();
  setUserAgent("Mozilla/5.0 (Linux; Android 14)");
});

describe("Render documents on this phone card", () => {
  it("uses the key the Rust pipeline reads", () => {
    // commands/print.rs: RENDER_DOCS_ON_PHONE_KEY
    expect(RENDER_DOCS_ON_PHONE_KEY).toBe("render_docs_on_phone");
  });

  it("starts off, and says what differs from a PC right under the switch", async () => {
    settingsBackend();
    render(<RenderDocsOnPhoneCard />);
    const flip = await screen.findByTestId("render-docs-switch");
    expect(flip).not.toBeChecked();
    expect(flip).toBeEnabled();
    const limits = screen.getByTestId("render-docs-limits");
    expect(limits).toHaveTextContent(/more pages/i);
    expect(limits).toHaveTextContent(/check the preview/i);
    // Scripts run on the phone now: the old "cut off" warning must be gone.
    expect(limits).not.toHaveTextContent(/cut off/i);
    expect(limits).not.toHaveTextContent(/no scripts/i);
  });

  it("writes the flag when switched on and off", async () => {
    settingsBackend();
    render(<RenderDocsOnPhoneCard />);
    const flip = await screen.findByTestId("render-docs-switch");
    fireEvent.click(flip);
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("set_setting", {
        key: "render_docs_on_phone",
        value: "true",
      }),
    );
    await waitFor(() => expect(flip).toBeChecked());
    fireEvent.click(flip);
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("set_setting", {
        key: "render_docs_on_phone",
        value: "false",
      }),
    );
  });

  it("shows the stored state", async () => {
    settingsBackend({ render_docs_on_phone: "true" });
    render(<RenderDocsOnPhoneCard />);
    const flip = await screen.findByTestId("render-docs-switch");
    await waitFor(() => expect(flip).toBeChecked());
    expect(await isRenderDocsOnPhone()).toBe(true);
  });

  it("explains that Print via PC wins while both are on", async () => {
    settingsBackend({ render_docs_on_phone: "true", print_via_pc: "true" });
    render(<RenderDocsOnPhoneCard />);
    expect(await screen.findByTestId("render-docs-via-pc")).toBeInTheDocument();
  });

  it("stays quiet when Print via PC is off", async () => {
    settingsBackend({ render_docs_on_phone: "true", print_via_pc: "false" });
    render(<RenderDocsOnPhoneCard />);
    await screen.findByTestId("render-docs-switch");
    expect(screen.queryByTestId("render-docs-via-pc")).not.toBeInTheDocument();
  });

  it("is not shown off Android", async () => {
    setUserAgent("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    settingsBackend();
    render(<RenderDocsOnPhoneCard />);
    await waitFor(() => expect(invoke).toHaveBeenCalled());
    expect(screen.queryByTestId("render-docs-switch")).not.toBeInTheDocument();
  });
});
