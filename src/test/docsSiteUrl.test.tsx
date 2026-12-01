import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import "@/lib/i18n";

let savedUrl: string | null = null;
const openExternalUrl = vi.fn(async (_url: string) => {});

vi.mock("@/lib/appUpdate", () => ({
  openExternalUrl: (url: string) => openExternalUrl(url),
}));
vi.mock("@/lib/share/client", () => ({
  getServiceUrl: async () => savedUrl,
  getSessionToken: async () => null,
  setServiceUrl: async () => {},
  register: async () => ({}),
  login: async () => ({}),
  endSession: async () => {},
  onSessionStarted: () => () => {},
  onSessionEnded: () => () => {},
}));
vi.mock("@/components/SyncStatusCard", () => ({ SyncStatusCard: () => null }));
vi.mock("@/components/HandleSuggestions", () => ({
  HandleSuggestions: () => null,
}));

import { docsSiteUrl } from "@/lib/share/session";
import { ShareSection } from "@/pages/settings/ShareSection";

describe("docsSiteUrl", () => {
  it("appends /docs to the server address", () => {
    expect(docsSiteUrl("https://share.example.com")).toBe(
      "https://share.example.com/docs",
    );
  });

  it("trims one or several trailing slashes and whitespace", () => {
    expect(docsSiteUrl("https://share.example.com/")).toBe(
      "https://share.example.com/docs",
    );
    expect(docsSiteUrl("  https://share.example.com///  ")).toBe(
      "https://share.example.com/docs",
    );
  });

  it("keeps a port and never doubles the slash", () => {
    expect(docsSiteUrl("http://192.168.1.5:3000/")).toBe(
      "http://192.168.1.5:3000/docs",
    );
  });

  it("is null when no address is set", () => {
    expect(docsSiteUrl(null)).toBeNull();
    expect(docsSiteUrl(undefined)).toBeNull();
    expect(docsSiteUrl("")).toBeNull();
    expect(docsSiteUrl("   ")).toBeNull();
  });
});

describe("Settings documentation row", () => {
  beforeEach(() => {
    openExternalUrl.mockClear();
    savedUrl = null;
  });

  const renderSection = () =>
    render(
      <MemoryRouter>
        <ShareSection />
      </MemoryRouter>,
    );

  it("opens <server>/docs when a server address is saved", async () => {
    savedUrl = "https://share.example.com";
    renderSection();
    const open = await screen.findByTestId("settings-docs-open");
    expect(screen.getByTestId("settings-docs-row")).toHaveTextContent(
      "https://share.example.com/docs",
    );
    fireEvent.click(open);
    await waitFor(() =>
      expect(openExternalUrl).toHaveBeenCalledWith(
        "https://share.example.com/docs",
      ),
    );
  });

  it("is hidden when no server address is set", async () => {
    renderSection();
    await screen.findByLabelText("Service URL");
    expect(screen.queryByTestId("settings-docs-row")).toBeNull();
  });
});
