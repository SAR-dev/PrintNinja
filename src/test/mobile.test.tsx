import { describe, it, expect, vi, beforeEach, beforeAll } from "vitest";
import {
  render,
  screen,
  fireEvent,
  waitFor,
  within,
} from "@testing-library/react";
import { MemoryRouter, Routes, Route, useLocation } from "react-router-dom";
import "@/lib/i18n";
import { Layout } from "@/components/Layout";
import { PrintPage } from "@/pages/Print";
import { HistoryPage } from "@/pages/History";
import { PrinterSetupPage } from "@/pages/PrinterSetup";
import { TemplatesPage } from "@/pages/Templates";
import { SettingsPage } from "@/pages/Settings";
import { DesignerPage } from "@/pages/Designer";
import { CanvasWorkspace } from "@/components/designer/CanvasWorkspace";
import { ScenePhoneView } from "@/pages/designer/scene/ScenePhoneView";
import type { Template } from "@/lib/scene/schema";
import { usePrintStore } from "@/lib/store/printStore";
import { useHistoryStore, type HistoryJob } from "@/lib/store/historyStore";
import { CARD_QUERY, PHONE_QUERY } from "@/lib/hooks/useMediaQuery";

// Templates page talks to the share service; stub it like templates.test.tsx.
const shareMock = vi.hoisted(() => ({
  getServiceUrl: vi.fn(async () => null as string | null),
  getSessionToken: vi.fn(async () => null as string | null),
  onSessionStarted: () => () => {},
  onSessionEnded: () => () => {},
  hasUnpublishedChanges: (t: {
    remote_id: string | null;
    published_at: string | null;
    updated_at: string;
  }) => !!t.remote_id && !!t.published_at && t.updated_at > t.published_at,
  fetchRemoteTemplate: vi.fn(async () => ({})),
  fetchCommunityTemplates: vi.fn(async () => []),
  saveRemoteTemplate: vi.fn(async () => {}),
  unsaveRemoteTemplate: vi.fn(async () => {}),
  RemoteTemplateNotFoundError: class extends Error {},
  ServerUnreachableError: class extends Error {},
}));
vi.mock("@/lib/share/client", () => shareMock);
vi.mock("@/lib/share/sync", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/share/sync")>();
  return {
    ...actual,
    downloadToLocal: vi.fn(async () => ({ id: 9, created: true })),
  };
});
const saveMock = vi.hoisted(() => ({
  saveRowToServer: vi.fn(async () => ({})),
  takeServerCopy: vi.fn(async () => ({})),
  deleteTemplateEverywhere: vi.fn(async () => {}),
}));
vi.mock("@/lib/share/save", () => saveMock);

// Phone-width matchMedia: the `max-width` queries above phone width match —
// PHONE_QUERY ("max-width: 767px") and CARD_QUERY ("max-width: 1099px").
// `min-width` queries (DESKTOP/NARROW/WIDE) do not. Desktop and jsdom default
// to no match, like the other suites.
const phoneMatchMedia = (query: string) =>
  ({
    matches: query === PHONE_QUERY || query === CARD_QUERY,
    media: query,
    onchange: null,
    addListener: vi.fn(),
    removeListener: vi.fn(),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    dispatchEvent: vi.fn(),
  }) as unknown as MediaQueryList;

beforeAll(() => {
  (globalThis as any).ResizeObserver =
    (globalThis as any).ResizeObserver ||
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    };
  Element.prototype.hasPointerCapture =
    Element.prototype.hasPointerCapture || (() => false);
  Element.prototype.scrollIntoView =
    Element.prototype.scrollIntoView || (() => {});
});

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...a: unknown[]) => invoke(...a),
}));
vi.mock("@/lib/templates/listTemplates", () => ({
  listTemplates: async () => [
    {
      id: 7,
      name: "Shipping label",
      page_w_mm: 100,
      page_h_mm: 150,
      orientation: "portrait",
      html: "<p>Hi</p>",
      css: "",
      compiled_css: "",
      compiled_key: "",
    },
  ],
}));
vi.mock("@/lib/hooks/useSystemPrinters", () => ({
  useSystemPrinters: () => ({
    printers: [{ id: "1", name: "Dock Zebra" }],
    refresh: async () => [{ id: "1", name: "Dock Zebra" }],
  }),
}));
vi.mock("sonner", () => ({
  toast: { success: vi.fn(), error: vi.fn(), dismiss: vi.fn() },
}));

const job = (over: Partial<HistoryJob>): HistoryJob => ({
  id: 1,
  batch_id: null,
  record_index: null,
  template_id: 3,
  printer_id: 1,
  source: "ui",
  source_url: null,
  status: "success",
  error: null,
  copies: 1,
  settings_json: null,
  rendered_html: null,
  idempotency_key: null,
  is_test: false,
  started_at: "2026-01-02T10:00:00Z",
  finished_at: "2026-01-02T10:00:02Z",
  duration_ms: 2000,
  timings_json: null,
  requested_by_device_id: null,
  template_revision: null,
  printed_by: null,
  printer_type: null,
  via_driver: null,
  result: null,
  ...over,
});

const JOBS = [
  job({ id: 1 }),
  job({ id: 2, status: "failed", error: "Paper out" }),
  job({
    id: 3,
    status: "success",
    is_test: true,
    printer_id: 2,
    source: "api",
  }),
];

function Where() {
  return <p data-testid="where">{useLocation().pathname}</p>;
}

describe("phone shell", () => {
  it("bottom bar has five slots and More opens Designer, Devices and Settings", async () => {
    window.matchMedia = phoneMatchMedia as typeof window.matchMedia;
    render(
      <MemoryRouter initialEntries={["/history"]}>
        <Layout>
          <Routes>
            <Route path="*" element={<Where />} />
          </Routes>
        </Layout>
      </MemoryRouter>,
    );
    const bar = screen.getByRole("navigation", { name: "Primary, bottom bar" });
    expect(within(bar).getAllByRole("link")).toHaveLength(4);
    for (const name of ["Print", "History", "Templates", "Printers"])
      expect(within(bar).getByRole("link", { name })).toBeInTheDocument();
    // Designer moved behind More.
    expect(within(bar).queryByRole("link", { name: "Designer" })).toBeNull();

    fireEvent.click(within(bar).getByRole("button", { name: "More" }));
    const dialog = await screen.findByRole("dialog");
    // The /devices page keeps one name on every platform (DESIGN
    // IMPROVEMENTS 4.9), phone nav included.
    for (const name of ["Designer", "Devices", "Automation", "Settings"])
      expect(within(dialog).getByRole("link", { name })).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("link", { name: "Designer" }));
    await waitFor(() =>
      expect(screen.getByTestId("where")).toHaveTextContent("/"),
    );
  });

  it("hides printers and Designer while Print via PC is on", async () => {
    window.matchMedia = phoneMatchMedia as typeof window.matchMedia;
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd === "get_setting" && args?.key === "print_via_pc") return "true";
      return null;
    });
    render(
      <MemoryRouter initialEntries={["/history"]}>
        <Layout>
          <Routes>
            <Route
              path="*"
              element={
                <>
                  <Where />
                </>
              }
            />
          </Routes>
        </Layout>
      </MemoryRouter>,
    );
    const bar = screen.getByRole("navigation", { name: "Primary, bottom bar" });
    await waitFor(() =>
      expect(within(bar).queryByRole("link", { name: "Printers" })).toBeNull(),
    );
    expect(within(bar).getAllByRole("link")).toHaveLength(3);
    for (const name of ["Print", "History", "Templates"])
      expect(within(bar).getByRole("link", { name })).toBeInTheDocument();

    fireEvent.click(within(bar).getByRole("button", { name: "More" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByRole("link", { name: "Designer" })).toBeNull();
    expect(
      within(dialog).getByRole("link", { name: "Devices" }),
    ).toBeInTheDocument();
  });
});

describe("phone Print page", () => {
  beforeEach(() => {
    window.matchMedia = phoneMatchMedia as typeof window.matchMedia;
    invoke.mockReset();
    usePrintStore.setState({
      printerId: "",
      templateId: "",
      dataUrl: "",
      httpMethod: "GET",
      copies: 1,
      records: 1,
      useTestData: false,
      pageRange: "",
      grayscale: false,
      orientation: "portrait",
      paperW: null,
      paperH: null,
      status: "idle",
      error: "",
      timings: null,
    });
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "enumerate_system_printers")
        return [{ id: "1", name: "Dock Zebra" }];
      if (cmd === "print_html") {
        return {
          success: true,
          job_id: "9",
          duration_ms: 120,
          timings: null,
        };
      }
      return null;
    });
  });

  it("shows one sticky Print bar with a full-width Print button and no printer picker", async () => {
    render(
      <MemoryRouter>
        <PrintPage />
      </MemoryRouter>,
    );
    const bar = await screen.findByTestId("print-action-bar");
    expect(bar).toHaveClass("sticky");
    // The printer is picked in the settings card; the bar owns just Print.
    expect(
      within(bar).queryByRole("combobox", { name: "Printer" }),
    ).not.toBeInTheDocument();
    // Exactly one Print button page-wide: the in-card one is phone-hidden.
    expect(screen.getAllByRole("button", { name: /^Print$/ })).toHaveLength(1);
    const print = within(bar).getByRole("button", { name: /^Print$/ });
    expect(print).toBeInTheDocument();
    expect(print).toHaveClass("w-full");
  });

  it("test data swaps the data link out for the sample note", async () => {
    usePrintStore.setState({ useTestData: true });
    render(
      <MemoryRouter>
        <PrintPage />
      </MemoryRouter>,
    );
    await screen.findByTestId("print-action-bar");
    // Test mode: the URL field is replaced by the sample note, not just
    // disabled — a phone shows one thing at a time.
    expect(screen.queryByLabelText("Data URL")).not.toBeInTheDocument();
    // Back to a data link and the field is on screen, enabled.
    fireEvent.click(screen.getByRole("radio", { name: "From a link" }));
    const url = await screen.findByLabelText("Data URL");
    expect(url).toBeEnabled();
  });

  it("caps the preview at 40dvh, expands on tap and collapses from the header", async () => {
    render(
      <MemoryRouter>
        <PrintPage />
      </MemoryRouter>,
    );
    await screen.findByTestId("print-action-bar");
    const region = await screen.findByRole("region", { name: "Print preview" });
    expect(region).toHaveClass("max-h-sheet-sm");

    const expand = screen.getByRole("button", { name: "Tap to expand" });
    fireEvent.click(expand);
    expect(region).toHaveClass("max-h-sheet-lg");
    fireEvent.click(screen.getByRole("button", { name: "Show less" }));
    expect(region).toHaveClass("max-h-sheet-sm");

    const toggle = screen.getByRole("button", { name: "Collapse preview" });
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    fireEvent.click(toggle);
    expect(
      screen.getByRole("button", { name: "Show preview" }),
    ).toHaveAttribute("aria-expanded", "false");
    expect(document.getElementById("print-preview-body-phone")).toHaveClass(
      "hidden",
    );
  });
});

describe("phone History page", () => {
  beforeEach(() => {
    window.matchMedia = phoneMatchMedia as typeof window.matchMedia;
    localStorage.clear();
    useHistoryStore.setState({ jobs: [], selectedJob: null });
    useHistoryStore.getState().clearFilter();
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "list_jobs") return JOBS;
      if (cmd === "list_printers")
        return [
          { id: 1, name: "Dock Zebra" },
          { id: 2, name: "Front desk" },
        ];
      return null;
    });
  });

  it("moves filters into a labeled sheet and shows removable chips", async () => {
    render(
      <MemoryRouter>
        <HistoryPage />
      </MemoryRouter>,
    );
    await screen.findByText("#2");
    // Inline controls are gone; only Search and the Filters button remain.
    expect(screen.queryByLabelText("Filter test jobs")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /Filters/ }));
    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByLabelText("Filter test jobs"),
    ).toBeInTheDocument();
    expect(within(dialog).getByLabelText("From date")).toBeInTheDocument();
    expect(within(dialog).getByLabelText("To date")).toBeInTheDocument();
    expect(
      within(dialog).getByRole("button", { name: /^Apply/ }),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByRole("button", { name: "Reset" }),
    ).toBeInTheDocument();

    fireEvent.click(within(dialog).getByLabelText("Filter test jobs"));
    fireEvent.click(await screen.findByText("Test only"));
    fireEvent.click(within(dialog).getByRole("button", { name: /^Apply/ }));
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    // One chip for the active filter; removing it restores the rows.
    const chip = await screen.findByRole("button", {
      name: "Remove Test only filter",
    });
    expect(screen.queryByText("#1")).not.toBeInTheDocument();
    fireEvent.click(chip);
    await waitFor(() => expect(screen.getByText("#1")).toBeInTheDocument());
    expect(
      screen.queryByRole("button", { name: /Remove .* filter/ }),
    ).toBeNull();
  });
});

describe("phone Printers page", () => {
  const PRINTERS = [
    {
      id: 1,
      name: "Dock Zebra",
      printer_type: "raw_tcp",
      address: "10.0.0.5:9100",
      status: "online",
      language: "pdf",
      paper_width_mm: 80,
      dpi: 203,
    },
    {
      id: 2,
      name: "Office HP",
      printer_type: "ipp",
      address: "http://10.0.0.9",
      status: "offline",
      language: "pdf",
      paper_width_mm: 80,
      dpi: 203,
    },
    {
      id: 3,
      name: "Counter USB",
      printer_type: "usb",
      address: "usb-1",
      language: "pdf",
      paper_width_mm: 80,
      dpi: 203,
    },
  ];

  beforeEach(() => {
    window.matchMedia = phoneMatchMedia as typeof window.matchMedia;
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "list_printers") return PRINTERS;
      if (cmd === "enumerate_system_printers") return [];
      return null;
    });
  });

  const renderPage = () =>
    render(
      <MemoryRouter>
        <PrinterSetupPage />
      </MemoryRouter>,
    );

  it("renders printer cards with icon-word status and no table", async () => {
    renderPage();
    await screen.findByText("Dock Zebra");
    expect(screen.queryByRole("table")).toBeNull();
    const list = screen.getByRole("list", { name: "Printers" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(3);
    // Status reads as an icon + word badge, including "Not checked".
    expect(screen.getByText("Online")).toBeInTheDocument();
    expect(screen.getByText("Offline")).toBeInTheDocument();
    expect(screen.getByText("Not checked")).toBeInTheDocument();
    expect(screen.getByText("10.0.0.5:9100")).toBeInTheDocument();
    // Primary Test print action keeps its accessible name.
    expect(
      screen.getByRole("button", { name: "Test print on Dock Zebra" }),
    ).toBeInTheDocument();
  });

  it("connection tabs still filter the cards", async () => {
    renderPage();
    await screen.findByText("Dock Zebra");
    fireEvent.mouseDown(screen.getByRole("tab", { name: "Network (2)" }));
    expect(screen.getByText("Office HP")).toBeInTheDocument();
    expect(screen.queryByText("Counter USB")).toBeNull();
  });

  it("tests and removes a printer from its card", async () => {
    renderPage();
    await screen.findByText("Dock Zebra");
    fireEvent.click(
      screen.getByRole("button", { name: "Test print on Dock Zebra" }),
    );
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("test_printer", {
        id: 1,
        kind: "page",
      }),
    );
    fireEvent.pointerDown(
      screen.getByRole("button", { name: "Actions for Dock Zebra" }),
    );
    fireEvent.click(
      await screen.findByRole("menuitem", { name: "Remove Dock Zebra" }),
    );
    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByText("Remove “Dock Zebra”?"),
    ).toBeInTheDocument();
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Remove printer" }),
    );
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("delete_printer", { id: 1 }),
    );
  });

  it("edits a printer from its card menu", async () => {
    renderPage();
    await screen.findByText("Dock Zebra");
    fireEvent.pointerDown(
      screen.getByRole("button", { name: "Actions for Dock Zebra" }),
    );
    fireEvent.click(
      await screen.findByRole("menuitem", { name: "Edit Dock Zebra" }),
    );
    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByRole("heading", { name: "Edit printer" }),
    ).toBeInTheDocument();
  });
});

describe("phone Templates page", () => {
  const base = {
    readme: "",
    summary: "",
    remote_id: null,
    published_at: null,
    origin: "own",
    origin_owner: null,
    withdrawn: false,
    updated_at: "2026-02-01T00:00:00Z",
    page_w_mm: 100,
    page_h_mm: 150,
  };
  const LIST = [
    { ...base, id: 1, name: "Shipping label" },
    {
      ...base,
      id: 2,
      name: "Receipt",
      remote_id: "r2",
      server_id: "r2",
      base_revision: 3,
      published_at: "2026-02-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
    },
    {
      ...base,
      id: 3,
      name: "Pallet tag",
      remote_id: "r3",
      server_id: "r3",
      base_revision: 2,
      published_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-03-01T00:00:00Z",
    },
  ];

  beforeEach(() => {
    window.matchMedia = phoneMatchMedia as typeof window.matchMedia;
    invoke.mockReset();
    saveMock.deleteTemplateEverywhere.mockReset();
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "list_templates") return LIST;
      if (cmd === "cache_list_conflicted") return [];
      return null;
    });
  });

  const renderPage = () =>
    render(
      <MemoryRouter initialEntries={["/templates"]}>
        <Routes>
          <Route
            path="*"
            element={
              <>
                <TemplatesPage />
                <Where />
              </>
            }
          />
        </Routes>
      </MemoryRouter>,
    );

  it("renders template cards with status and page size, no table", async () => {
    renderPage();
    await screen.findByText("Shipping label");
    expect(screen.queryByRole("table")).toBeNull();
    const list = screen.getByRole("list", { name: "My templates" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(3);
    expect(screen.getByText("Not on the server")).toBeInTheDocument();
    expect(screen.getAllByText("100 × 150 mm")).toHaveLength(3);
  });

  it("offers New on a phone and deep-links to the label chooser", async () => {
    renderPage();
    await screen.findByText("Shipping label");
    fireEvent.pointerDown(screen.getByRole("button", { name: "New" }), {
      button: 0,
      ctrlKey: false,
    });
    fireEvent.click(
      await screen.findByRole("menuitem", { name: "New label template" }),
    );
    await waitFor(() =>
      expect(screen.getByTestId("where")).toHaveTextContent("/"),
    );
  });

  it("tapping a card opens the designer", async () => {
    renderPage();
    await screen.findByText("Receipt");
    fireEvent.click(screen.getByText("Receipt"));
    await waitFor(() =>
      expect(screen.getByTestId("where")).toHaveTextContent("/template/2"),
    );
  });

  it("sort dropdown reorders the cards", async () => {
    renderPage();
    await screen.findByText("Shipping label");
    const list = screen.getByRole("list", { name: "My templates" });
    const names = () =>
      within(list)
        .getAllByRole("listitem")
        .map((li) => li.querySelector("p")?.textContent);
    // The dropdown defaults to the active sort (last updated), not the
    // placeholder — and the cards follow it.
    expect(
      screen.getByRole("combobox", { name: "Sort templates" }),
    ).toHaveTextContent("Recently updated");
    expect(names()).toEqual(["Pallet tag", "Shipping label", "Receipt"]);
    fireEvent.click(screen.getByRole("combobox", { name: "Sort templates" }));
    fireEvent.click(await screen.findByRole("option", { name: "Name (A–Z)" }));
    await waitFor(() =>
      expect(names()).toEqual(["Pallet tag", "Receipt", "Shipping label"]),
    );
  });

  it("card menu prints and deletes", async () => {
    renderPage();
    await screen.findByText("Shipping label");
    fireEvent.pointerDown(
      screen.getByRole("button", { name: "Actions for Shipping label" }),
    );
    fireEvent.click(await screen.findByRole("menuitem", { name: "Print" }));
    await waitFor(() =>
      expect(screen.getByTestId("where")).toHaveTextContent("/print"),
    );
    expect(usePrintStore.getState().templateId).toBe("1");

    fireEvent.pointerDown(
      screen.getByRole("button", { name: "Actions for Receipt" }),
    );
    fireEvent.click(
      await screen.findByRole("menuitem", {
        name: "Delete Receipt everywhere",
      }),
    );
    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByText("Delete “Receipt” everywhere?"),
    ).toBeInTheDocument();
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Delete template" }),
    );
    await waitFor(() =>
      expect(saveMock.deleteTemplateEverywhere).toHaveBeenCalled(),
    );
  });
});

describe("phone History cards", () => {
  beforeEach(() => {
    window.matchMedia = phoneMatchMedia as typeof window.matchMedia;
    localStorage.clear();
    useHistoryStore.setState({ jobs: [], selectedJob: null });
    useHistoryStore.getState().clearFilter();
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd === "list_jobs") return JOBS;
      if (cmd === "list_printers")
        return [
          { id: 1, name: "Dock Zebra" },
          { id: 2, name: "Front desk" },
        ];
      if (cmd === "reprint_job") return job({ id: 100 + args.id });
      if (cmd === "delete_job") return null;
      return null;
    });
  });

  const renderPage = () =>
    render(
      <MemoryRouter>
        <HistoryPage />
      </MemoryRouter>,
    );

  it("renders job cards with status and printer, no table", async () => {
    renderPage();
    await screen.findByText("#2");
    expect(screen.queryByRole("table")).toBeNull();
    const list = screen.getByRole("list", { name: "Print jobs" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(3);
    expect(screen.getByText("Failed")).toBeInTheDocument();
    expect(screen.getByText("Paper out")).toBeInTheDocument();
    // Checkboxes stay hidden until selection mode is asked for.
    expect(screen.queryByRole("checkbox")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Select" }));
    // Checkbox multi-select keeps its accessible names in card mode.
    expect(
      screen.getByRole("checkbox", { name: "Select row 1" }),
    ).toBeInTheDocument();
  });

  it("tapping a card opens the details", async () => {
    renderPage();
    await screen.findByText("#1");
    fireEvent.click(screen.getByText("#1"));
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
  });

  it("reprints a job from its card", async () => {
    renderPage();
    await screen.findByText("#1");
    // Reprint is the card's primary one-tap action, not a menu item.
    fireEvent.click(screen.getByRole("button", { name: "Reprint job 1" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("Reprint job #1?")).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Reprint" }));
    await waitFor(() =>
      expect(
        invoke.mock.calls.filter((c) => c[0] === "reprint_job"),
      ).toHaveLength(1),
    );
  });

  it("selection shows a sticky bulk bar", async () => {
    renderPage();
    await screen.findByText("#1");
    fireEvent.click(screen.getByRole("button", { name: "Select" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Select row 1" }));
    const bar = await screen.findByText("1 selected");
    expect(bar.parentElement).toHaveClass("sticky");
  });

  it("tapping a card in selection mode toggles its checkbox", async () => {
    renderPage();
    await screen.findByText("#1");
    fireEvent.click(screen.getByRole("button", { name: "Select" }));
    fireEvent.click(screen.getByText("#1"));
    expect(
      screen.getByRole("checkbox", { name: "Select row 1" }),
    ).toBeChecked();
    // The tap selected the row; it did not open the details.
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

// Landscape phone: coarse pointer, short height, desktop width.
const landscapeMatchMedia = (query: string) =>
  ({
    matches: query.includes("max-height: 500px"),
    media: query,
    onchange: null,
    addListener: vi.fn(),
    removeListener: vi.fn(),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    dispatchEvent: vi.fn(),
  }) as unknown as MediaQueryList;

describe("landscape phone shell", () => {
  function renderShell(path = "/printers") {
    return render(
      <MemoryRouter initialEntries={[path]}>
        <Layout>
          <Routes>
            <Route
              path="*"
              element={
                <>
                  <Where />
                </>
              }
            />
          </Routes>
        </Layout>
      </MemoryRouter>,
    );
  }

  it("forces the icon rail and swaps the wide search for the icon button", () => {
    window.matchMedia = landscapeMatchMedia as typeof window.matchMedia;
    renderShell();
    // Icon rail instead of the open sidebar.
    expect(document.querySelector("aside")).toHaveClass("w-14");
    expect(
      screen.queryByRole("button", { name: "Collapse sidebar" }),
    ).toBeNull();
    // Palette stays reachable through the icon button; the wide field hides.
    expect(screen.getAllByRole("button", { name: "Search" })).toHaveLength(1);
  });
});

describe("phone Designer page", () => {
  const TEMPLATE_ROW = {
    id: 1,
    name: "Receipt",
    page_w_mm: 80,
    page_h_mm: 200,
    orientation: "portrait",
    html: "<p>hi</p>",
    css: "",
    compiled_css: "",
    compiled_key: "",
  };

  beforeEach(() => {
    window.matchMedia = phoneMatchMedia as typeof window.matchMedia;
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string) => {
      if (
        cmd === "list_templates" ||
        cmd === "list_fonts" ||
        cmd === "list_printers" ||
        cmd === "list_datasets" ||
        cmd === "list_profiles"
      )
        return [];
      if (cmd === "get_template") return { ...TEMPLATE_ROW, origin: "own" };
      return null;
    });
  });

  const renderDesigner = () =>
    render(
      <MemoryRouter initialEntries={["/"]}>
        <DesignerPage />
      </MemoryRouter>,
    );

  // Phones show a viewer with a section picker; sample data and simple
  // values can be edited, but none of the desktop editor exists here.

  it("is a read-only viewer: notice and section picker, no editor", async () => {
    renderDesigner();
    // The header names the open template; the notice says phones don't edit.
    expect(
      await screen.findByRole("heading", { name: "Shipping label" }),
    ).toBeInTheDocument();
    expect(screen.getByTestId("designer-phone-notice")).toHaveTextContent(
      /On a phone you can create templates, change sample data/,
    );
    expect(screen.getByTestId("designer-phone-sections")).toBeInTheDocument();
    // The desktop editor controls do not exist on a phone.
    expect(
      screen.queryByRole("tablist", { name: "Designer views" }),
    ).toBeNull();
    expect(document.querySelector("div.cm-editor")).toBeNull();
  });

  it("offers publishing from the header menu, as the desktop toolbar does", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (
        cmd === "list_templates" ||
        cmd === "list_fonts" ||
        cmd === "list_printers" ||
        cmd === "list_datasets" ||
        cmd === "list_profiles"
      )
        return [];
      if (cmd === "get_template")
        return {
          ...TEMPLATE_ROW,
          origin: "own",
          remote_id: "11111111-2222-3333-4444-555555555555",
          server_id: "11111111-2222-3333-4444-555555555555",
          published_at: null,
        };
      return null;
    });
    renderDesigner();
    await screen.findByTestId("designer-phone-sections");
    const more = screen.getByRole("button", { name: "More" });
    fireEvent.keyDown(more, { key: "Enter" });
    const toggle = await screen.findByTestId("template-visibility-menu");
    // A template on the server can be switched Public from a phone.
    expect(toggle).toHaveAttribute("aria-checked", "false");
    expect(toggle).not.toHaveAttribute("data-disabled");
  });

  it("offers sample data as the one editable section, with a sticky Save", async () => {
    renderDesigner();
    await screen.findByTestId("designer-phone-sections");
    fireEvent.click(screen.getByTestId("designer-phone-sections"));
    fireEvent.click(await screen.findByRole("option", { name: "Sample data" }));
    // The sample data panel is on screen, with the built-in fallback
    // dataset.
    expect(
      screen.getByRole("button", { name: "Edit sample data" }),
    ).toBeInTheDocument();
    // The phone keeps one Save: the sticky one, disabled until something
    // changes.
    const save = screen.getByTestId("designer-phone-save");
    expect(save.closest("div.sticky")).not.toBeNull();
    expect(save).toBeDisabled();
    expect(screen.getAllByRole("button", { name: "Save" })).toHaveLength(1);
  });

  it("opens the new label dialog from the ?new=scene deep link", async () => {
    window.matchMedia = phoneMatchMedia as typeof window.matchMedia;
    render(
      <MemoryRouter initialEntries={["/?new=scene"]}>
        <DesignerPage />
      </MemoryRouter>,
    );
    expect(await screen.findByText("New label template")).toBeInTheDocument();
  });

  it("shows the real page size in the Details section", async () => {
    renderDesigner();
    await screen.findByTestId("designer-phone-sections");
    fireEvent.click(screen.getByTestId("designer-phone-sections"));
    fireEvent.click(await screen.findByRole("option", { name: "Details" }));
    // The hydrated template is 100 × 150 mm.
    expect(screen.getByText("100 × 150 mm")).toBeInTheDocument();
  });

  it("edits code in plain textareas, with no CodeMirror", async () => {
    renderDesigner();
    await screen.findByTestId("designer-phone-sections");
    fireEvent.click(screen.getByTestId("designer-phone-sections"));
    fireEvent.click(await screen.findByRole("option", { name: "Code" }));
    const html = screen.getByTestId(
      "designer-phone-html",
    ) as HTMLTextAreaElement;
    const css = screen.getByTestId("designer-phone-css") as HTMLTextAreaElement;
    expect(html.value).toContain("Hi");
    fireEvent.change(html, { target: { value: "<p>changed</p>" } });
    expect(html.value).toBe("<p>changed</p>");
    expect(css).toBeInTheDocument();
    expect(document.querySelector("div.cm-editor")).toBeNull();
    expect(screen.getByTestId("designer-phone-code-save")).toBeInTheDocument();
  });

  it("toggles between sample values and raw fields in the label preview", async () => {
    const template: Template = {
      format: "scene",
      media: { kind: "label", width_mm: 40, height_mm: 50 },
      elements: [
        {
          type: "text",
          at: { x_mm: 2, y_mm: 2 },
          size: { w_mm: 30, h_mm: 6 },
          content: "{{name}}",
          style: { size_mm: 3 },
        },
      ],
    };
    render(
      <ScenePhoneView
        template={template}
        templateName="Tag"
        sampleJson='{"name":"Aiko"}'
        samplePanel={null}
        readme=""
        dpi={null}
        dirty={false}
        onSave={() => {}}
        canSave={false}
      />,
    );
    expect(await screen.findByText("Aiko")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("switch", { name: "Show sample data" }));
    expect(await screen.findByText("{{name}}")).toBeInTheDocument();
  });

  it("edits a label element's value through the phone sheet", async () => {
    const template: Template = {
      format: "scene",
      media: { kind: "label", width_mm: 40, height_mm: 50 },
      elements: [
        {
          type: "text",
          at: { x_mm: 2, y_mm: 2 },
          size: { w_mm: 30, h_mm: 6 },
          content: "Hello",
          style: { size_mm: 3 },
        },
      ],
    };
    const onUpdateSelected = vi.fn();
    render(
      <ScenePhoneView
        template={template}
        templateName="Tag"
        sampleJson="{}"
        samplePanel={null}
        readme=""
        dpi={null}
        dirty={false}
        onSave={() => {}}
        canSave={false}
        onUpdateSelected={onUpdateSelected}
        selection={{ path: [0] }}
        onSelect={() => {}}
      />,
    );
    fireEvent.click(screen.getByTestId("scene-phone-sections"));
    fireEvent.click(await screen.findByRole("option", { name: "Edit values" }));
    const input = screen.getByTestId("designer-phone-element-value");
    fireEvent.change(input, { target: { value: "Changed" } });
    const update = onUpdateSelected.mock.calls[0][0] as (el: any) => any;
    expect(update(template.elements[0])).toMatchObject({ content: "Changed" });
  });
});

describe("canvas touch zoom", () => {
  it("pinch scales the page and double-tap toggles fit", () => {
    render(
      <CanvasWorkspace
        html="<p>hi</p>"
        css=""
        compiledCss=""
        data={{}}
        pageWidthMm={80}
        pageHeightMm={200}
      />,
    );
    const scroll = screen.getByTestId("canvas-scroll");
    // Fit in jsdom: the readout shows 100% once (the picker says "Fit").
    expect(screen.getAllByText("100%")).toHaveLength(1);
    // Pinch out: 100px apart to 200px apart doubles the zoom. Both the
    // readout and the picker (now "custom") show 200%.
    fireEvent.touchStart(scroll, {
      touches: [
        { clientX: 0, clientY: 0 },
        { clientX: 100, clientY: 0 },
      ],
    });
    fireEvent.touchMove(scroll, {
      touches: [
        { clientX: 0, clientY: 0 },
        { clientX: 200, clientY: 0 },
      ],
    });
    fireEvent.touchEnd(scroll, { touches: [] });
    expect(screen.getAllByText("200%")).toHaveLength(2);
    // Double-tap returns to fit.
    const tap = () => {
      fireEvent.touchStart(scroll, {
        touches: [{ clientX: 50, clientY: 50 }],
      });
      fireEvent.touchEnd(scroll, { touches: [] });
    };
    tap();
    tap();
    expect(screen.getAllByText("100%")).toHaveLength(1);
  });
});

describe("phone Settings page", () => {
  beforeEach(() => {
    window.matchMedia = phoneMatchMedia as typeof window.matchMedia;
    invoke.mockReset();
    invoke.mockResolvedValue(null);
    localStorage.clear();
  });

  const renderSettings = (path = "/settings") =>
    render(
      <MemoryRouter initialEntries={[path]}>
        <SettingsPage />
      </MemoryRouter>,
    );

  it("lists sections with summaries instead of tabs", () => {
    renderSettings();
    expect(
      screen.queryByRole("tablist", { name: "Settings sections" }),
    ).toBeNull();
    for (const name of [
      "Setup",
      "General",
      "Background",
      "Account & sync",
      "Data & network",
      "Retention",
      "Diagnostics",
    ]) {
      expect(
        screen.getByRole("button", { name: new RegExp(name) }),
      ).toBeInTheDocument();
    }
    expect(screen.getByText("How long jobs are kept")).toBeInTheDocument();
  });

  it("opens a section with a back arrow and returns to the list", async () => {
    renderSettings();
    fireEvent.click(screen.getByRole("button", { name: /Retention/ }));
    expect(
      await screen.findByLabelText("Keep history for (days)"),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("tablist", { name: "Settings sections" }),
    ).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: /Diagnostics/ }),
      ).toBeInTheDocument(),
    );
  });

  it("opens an explicit section URL in detail view", async () => {
    renderSettings("/settings?section=share");
    expect(
      await screen.findByRole("button", { name: "Back" }),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("tablist", { name: "Settings sections" }),
    ).toBeNull();
  });
});
