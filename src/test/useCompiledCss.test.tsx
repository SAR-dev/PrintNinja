import { renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const compile = vi.fn();
vi.mock("@/lib/templates/compileTemplateCss", () => ({
  compileTemplateCss: (...args: unknown[]) => compile(...args),
}));

import { useCompiledCss } from "@/lib/templates/useCompiledCss";

describe("useCompiledCss", () => {
  beforeEach(() => compile.mockReset());

  it("clears stale CSS when a compile fails", async () => {
    compile.mockResolvedValueOnce({ css: ".a{}", key: "a" });
    const { result, rerender } = renderHook(
      ({ html }) => useCompiledCss(html),
      {
        initialProps: { html: "<p>a</p>" },
      },
    );
    await waitFor(() => expect(result.current).toBe(".a{}"));

    compile.mockResolvedValueOnce({ css: "", key: "" });
    rerender({ html: "<p>b</p>" });
    await waitFor(() => expect(result.current).toBe(""));
  });
});
