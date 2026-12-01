import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import "@/lib/i18n";

const agent = vi.fn();
vi.mock("@/lib/agent/commands", () => ({
  agent: (...a: unknown[]) => agent(...a),
}));

import { PrinterProbePage } from "@/pages/PrinterProbe";

const PRINTER = { id: 7, name: "B-FP2D", language: "escpos" };
const OK = {
  ok: true,
  bytesSent: 10,
  timingsMs: {},
  effectiveOptions: {},
};

beforeEach(() => {
  agent.mockReset();
  agent.mockImplementation(async (cmd: string) => {
    if (cmd === "list_printers") return [PRINTER];
    if (cmd === "send_raw_bytes") return OK;
    return null;
  });
});

const renderPage = () =>
  render(
    <MemoryRouter>
      <PrinterProbePage />
    </MemoryRouter>,
  );

const sends = () => agent.mock.calls.filter((c) => c[0] === "send_raw_bytes");

describe("printer probe page", () => {
  it("keeps Run disabled until a test is picked, and a single printer is preselected", async () => {
    renderPage();
    const start = await screen.findByTestId("printer-probe-start");
    expect(start).toBeDisabled();
    fireEvent.click(screen.getByTestId("printer-probe-test-t01"));
    await waitFor(() => expect(start).toBeEnabled());
  });

  it("selects a whole language group at once", async () => {
    renderPage();
    await screen.findByTestId("printer-probe-start");
    fireEvent.click(screen.getByTestId("printer-probe-group-zpl"));
    fireEvent.click(screen.getByTestId("printer-probe-start"));
    await screen.findByTestId("printer-probe-run");
    expect(sends()).toHaveLength(1);
    expect(screen.getByTestId("printer-probe-run")).toHaveTextContent("ZPL");
  });

  it("sends the chosen tests one at a time and summarizes the answers", async () => {
    renderPage();
    await screen.findByTestId("printer-probe-start");
    fireEvent.click(screen.getByTestId("printer-probe-test-t01"));
    fireEvent.click(screen.getByTestId("printer-probe-test-t02"));
    fireEvent.click(screen.getByTestId("printer-probe-start"));

    await screen.findByTestId("printer-probe-answer-printed");
    // Only the first job has gone out; the second waits for the answer.
    expect(sends()).toHaveLength(1);
    expect(sends()[0][1]).toMatchObject({ printer_id: 7, options: null });
    fireEvent.click(screen.getByTestId("printer-probe-answer-printed"));

    await waitFor(() => expect(sends()).toHaveLength(2));
    await screen.findByTestId("printer-probe-answer-nothing");
    fireEvent.click(screen.getByTestId("printer-probe-answer-nothing"));

    const summary = await screen.findByTestId("printer-probe-summary");
    expect(summary).toHaveTextContent("T01");
    expect(summary).toHaveTextContent("T01 ESC/POS / Text only: printed");
    expect(summary).toHaveTextContent("T02");
    expect(summary).toHaveTextContent("nothing");
  });

  it("passes slow pacing for the test that asks for it", async () => {
    renderPage();
    await screen.findByTestId("printer-probe-start");
    fireEvent.click(screen.getByTestId("printer-probe-test-t04"));
    fireEvent.click(screen.getByTestId("printer-probe-start"));
    await screen.findByTestId("printer-probe-answer-printed");
    expect(sends()[0][1].options).toEqual({
      chunkBytes: 64,
      chunkPauseMs: 120,
    });
  });

  it("waits for a power cycle after a printer error before the next job", async () => {
    renderPage();
    await screen.findByTestId("printer-probe-start");
    fireEvent.click(screen.getByTestId("printer-probe-test-t01"));
    fireEvent.click(screen.getByTestId("printer-probe-test-t02"));
    fireEvent.click(screen.getByTestId("printer-probe-start"));
    await screen.findByTestId("printer-probe-answer-printer_error");
    fireEvent.click(screen.getByTestId("printer-probe-answer-printer_error"));

    const cont = await screen.findByTestId("printer-probe-continue");
    expect(sends()).toHaveLength(1);
    fireEvent.click(cont);
    await waitFor(() => expect(sends()).toHaveLength(2));
  });

  it("records a failed send and lets the run continue", async () => {
    agent.mockImplementation(async (cmd: string) => {
      if (cmd === "list_printers") return [PRINTER];
      if (cmd === "send_raw_bytes")
        return { ...OK, ok: false, error: "link lost" };
      return null;
    });
    renderPage();
    await screen.findByTestId("printer-probe-start");
    fireEvent.click(screen.getByTestId("printer-probe-test-t01"));
    fireEvent.click(screen.getByTestId("printer-probe-start"));
    const cont = await screen.findByTestId("printer-probe-continue");
    expect(screen.getByTestId("printer-probe-run")).toHaveTextContent(
      "link lost",
    );
    fireEvent.click(cont);
    const summary = await screen.findByTestId("printer-probe-summary");
    expect(summary).toHaveTextContent("send_error (link lost)");
  });
});
