import { describe, it, expect, vi } from "vitest";
import { render, waitFor } from "@testing-library/react";
import "@/lib/i18n";

// The encoder answers "cannot encode" (null) — the branch that shows why.
vi.mock("@/lib/agent/commands", () => ({
  agent: vi.fn(async () => null),
}));

import { SceneCanvas } from "@/pages/designer/scene/SceneCanvas";
import { blankTemplate, defaultElement } from "@/lib/scene/editor-model";
import type { Element, Template } from "@/lib/scene/schema";

/** One frame holding `n` text children — what a badge label is made of. */
const withFrame = (n: number): Template => {
  const frame = defaultElement("frame");
  if (frame.type !== "frame") throw new Error("expected a frame");
  const children: Element[] = Array.from({ length: n }, () =>
    defaultElement("text"),
  );
  return { ...blankTemplate(), elements: [{ ...frame, children }] };
};

const draw = (template: Template) => (
  <SceneCanvas
    template={template}
    selection={null}
    onSelect={() => undefined}
    record={null}
    showSample={false}
    dpi={null}
  />
);

describe("SceneCanvas", () => {
  it("survives switching to a label whose frame holds a different number of children", () => {
    const { rerender, container } = render(draw(withFrame(1)));
    rerender(draw(withFrame(4)));
    rerender(draw(withFrame(0)));
    rerender(draw(withFrame(2)));
    expect(container.querySelector("svg")).not.toBeNull();
  });

  it("survives a barcode whose encoding comes back empty", async () => {
    // Without a backend the encode call fails, so the symbol goes from
    // "encoding…" to a reason text — that branch must not add a hook.
    const template: Template = {
      ...blankTemplate(),
      elements: [
        { ...defaultElement("barcode"), value: "12345" } as Element,
        { ...defaultElement("qr"), value: "hello" } as Element,
      ],
    };
    const { container } = render(draw(template));
    await waitFor(
      () =>
        expect(container.querySelectorAll("text").length).toBeGreaterThan(0),
      { timeout: 2000 },
    );
    await new Promise((r) => setTimeout(r, 400));
    expect(container.querySelector("svg")).not.toBeNull();
  });
});
