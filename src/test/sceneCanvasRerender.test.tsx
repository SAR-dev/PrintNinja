import { describe, it, expect } from "vitest";
import { render } from "@testing-library/react";
import "@/lib/i18n";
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
});
