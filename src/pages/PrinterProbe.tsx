/**
 * Printer probe (developer tools, off by default — Settings → Diagnostics →
 * Developer tools). When a printer accepts bytes but prints nothing, the
 * cause is usually the wrong command language or an image command it does
 * not understand. This page sends a chosen set of small test jobs, one at
 * a time, over the real send path and asks after each one whether it came
 * out, so the combination that works is found by looking at the paper.
 *
 * "Sent" only means the bytes left the phone; the person is the one who
 * knows whether anything printed, so every job asks.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { agent } from "@/lib/agent/commands";
import type { PrinterRow } from "@/lib/agent/types";
import { describeError } from "@/lib/errors";
import { toBase64 } from "./raw-console/parse";
import {
  PROBE_LANGUAGES,
  PROBE_TESTS,
  summarize,
  type ProbeOutcome,
  type ProbeResult,
  type ProbeTest,
} from "./printer-probe/catalog";

type Phase =
  | "idle"
  | "sending"
  | "asking"
  | "send_failed"
  | "power_cycle"
  | "done";

interface Run {
  queue: ProbeTest[];
  index: number;
  phase: Phase;
  results: ProbeResult[];
  error?: string;
}

const OUTCOMES: ProbeOutcome[] = ["printed", "nothing", "printer_error"];

export function PrinterProbePage() {
  const { t } = useTranslation();
  const [printers, setPrinters] = useState<PrinterRow[] | null>(null);
  const [printerId, setPrinterId] = useState("");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [run, setRun] = useState<Run | null>(null);
  const [copied, setCopied] = useState(false);
  // A new run must not be steered by a send that belongs to the old one.
  const runToken = useRef(0);

  useEffect(() => {
    void agent("list_printers", {})
      .then((rows) => {
        setPrinters(rows);
        if (rows.length === 1) setPrinterId(String(rows[0].id));
      })
      .catch(() => setPrinters([]));
  }, []);

  const printer = useMemo(
    () => printers?.find((p) => p.id === Number(printerId)) ?? null,
    [printers, printerId],
  );

  const toggle = (id: string, on: boolean) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });

  const setGroup = (language: string, on: boolean) =>
    setSelected((prev) => {
      const next = new Set(prev);
      for (const tst of PROBE_TESTS) {
        if (tst.language !== language) continue;
        if (on) next.add(tst.id);
        else next.delete(tst.id);
      }
      return next;
    });

  const sendOne = async (
    token: number,
    queue: ProbeTest[],
    index: number,
    results: ProbeResult[],
  ) => {
    if (!printer) return;
    const test = queue[index];
    setRun({ queue, index, phase: "sending", results });
    let phase: Phase = "asking";
    let error: string | undefined;
    try {
      const report = await agent("send_raw_bytes", {
        printer_id: printer.id,
        data_base64: toBase64(test.bytes()),
        options: test.pacing ?? null,
      });
      if (!report.ok) {
        phase = "send_failed";
        error = report.error ?? "?";
      }
    } catch (e) {
      phase = "send_failed";
      error = describeError(e);
    }
    if (token !== runToken.current) return;
    setRun({ queue, index, phase, results, error });
  };

  const start = () => {
    const queue = PROBE_TESTS.filter((tst) => selected.has(tst.id));
    if (!printer || queue.length === 0) return;
    runToken.current += 1;
    setCopied(false);
    void sendOne(runToken.current, queue, 0, []);
  };

  const advance = (results: ProbeResult[]) => {
    if (!run) return;
    const next = run.index + 1;
    if (next >= run.queue.length) {
      setRun({ ...run, phase: "done", results });
      return;
    }
    void sendOne(runToken.current, run.queue, next, results);
  };

  const answer = (outcome: ProbeOutcome, detail?: string) => {
    if (!run) return;
    const test = run.queue[run.index];
    const results = [...run.results, { id: test.id, outcome, detail }];
    if (outcome === "printer_error") {
      // A command error can leave the printer ignoring later jobs until it
      // is restarted, so wait for the person before sending more.
      if (run.index + 1 >= run.queue.length) {
        setRun({ ...run, phase: "done", results });
      } else {
        setRun({ ...run, phase: "power_cycle", results });
      }
      return;
    }
    advance(results);
  };

  const stop = () => {
    runToken.current += 1;
    setRun((r) => (r ? { ...r, phase: "done" } : r));
  };

  const reset = () => {
    runToken.current += 1;
    setRun(null);
  };

  const current = run ? run.queue[run.index] : null;
  const summaryText =
    run?.phase === "done" && printer
      ? summarize(run.results, printer.name, printer.language)
      : "";
  const worked = run?.results.filter((r) => r.outcome === "printed") ?? [];

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(summaryText);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };

  return (
    <div className="mx-auto w-full max-w-3xl space-y-4 p-4">
      <div>
        <h1 className="text-xl font-semibold">{t("printer_probe.title")}</h1>
        <p className="mt-1 text-sm text-muted-foreground">
          {t("printer_probe.hint")}
        </p>
        <p className="mt-1 text-sm">
          <Link className="underline" to="/raw-console">
            {t("printer_probe.raw_console_link")}
          </Link>
        </p>
      </div>

      <div className="rounded-md border border-destructive/40 bg-destructive/5 p-3 text-sm text-destructive">
        {t("printer_probe.warning")}
      </div>

      {run === null && (
        <>
          <Card>
            <CardHeader>
              <CardTitle className="text-base">
                {t("printer_probe.printer")}
              </CardTitle>
            </CardHeader>
            <CardContent className="space-y-2">
              <Label htmlFor="printer-probe-printer" className="sr-only">
                {t("printer_probe.printer")}
              </Label>
              <Select
                value={printerId}
                onValueChange={setPrinterId}
                disabled={printers === null}
              >
                <SelectTrigger id="printer-probe-printer">
                  <SelectValue placeholder={t("printer_probe.pick_printer")} />
                </SelectTrigger>
                <SelectContent>
                  {printers?.map((p) => (
                    <SelectItem key={p.id} value={String(p.id)}>
                      {p.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              {printers !== null && printers.length === 0 && (
                <p className="text-sm text-muted-foreground">
                  {t("printer_probe.no_printers")}
                </p>
              )}
              <p className="text-xs text-muted-foreground">
                {t("printer_probe.mode_note")}
              </p>
            </CardContent>
          </Card>

          {PROBE_LANGUAGES.map((lang) => {
            const tests = PROBE_TESTS.filter((x) => x.language === lang.id);
            const all = tests.every((x) => selected.has(x.id));
            return (
              <Card key={lang.id}>
                <CardHeader className="flex-row items-center justify-between space-y-0">
                  <CardTitle className="text-base">{lang.label}</CardTitle>
                  <label className="flex items-center gap-2 text-sm">
                    <input
                      type="checkbox"
                      data-testid={`printer-probe-group-${lang.id}`}
                      checked={all}
                      onChange={(e) => setGroup(lang.id, e.target.checked)}
                    />
                    {t("printer_probe.select_group")}
                  </label>
                </CardHeader>
                <CardContent className="space-y-2">
                  {tests.map((tst) => (
                    <label
                      key={tst.id}
                      className="flex cursor-pointer items-start gap-3 rounded-md border p-2 text-sm"
                    >
                      <input
                        type="checkbox"
                        className="mt-1"
                        data-testid={`printer-probe-test-${tst.id}`}
                        checked={selected.has(tst.id)}
                        onChange={(e) => toggle(tst.id, e.target.checked)}
                      />
                      <span>
                        <span className="font-medium">
                          {tst.tag} · {tst.label}
                        </span>
                        <span className="mt-0.5 block text-xs text-muted-foreground">
                          {tst.description}
                        </span>
                      </span>
                    </label>
                  ))}
                </CardContent>
              </Card>
            );
          })}

          <div className="sticky bottom-2 flex flex-wrap items-center gap-2 rounded-md border bg-background p-3">
            <Button
              data-testid="printer-probe-start"
              onClick={start}
              disabled={!printer || selected.size === 0}
            >
              {t("printer_probe.start", { count: selected.size })}
            </Button>
            <Button variant="outline" onClick={() => setSelected(new Set())}>
              {t("printer_probe.clear")}
            </Button>
            <Button
              variant="outline"
              onClick={() => setSelected(new Set(PROBE_TESTS.map((x) => x.id)))}
            >
              {t("printer_probe.select_all")}
            </Button>
          </div>
        </>
      )}

      {run && run.phase !== "done" && current && (
        <Card data-testid="printer-probe-run">
          <CardHeader>
            <CardTitle className="text-base">
              {t("printer_probe.progress", {
                index: run.index + 1,
                total: run.queue.length,
              })}
            </CardTitle>
          </CardHeader>
          <CardContent className="space-y-3">
            <p className="text-sm font-medium">
              {current.tag} ·{" "}
              {PROBE_LANGUAGES.find((l) => l.id === current.language)?.label} ·{" "}
              {current.label}
            </p>

            {run.phase === "sending" && (
              <p className="text-sm text-muted-foreground">
                {t("printer_probe.sending")}
              </p>
            )}

            {run.phase === "asking" && (
              <>
                <p className="text-sm">
                  {t("printer_probe.ask", { tag: current.tag })}
                </p>
                <div className="grid gap-2">
                  {OUTCOMES.map((o) => (
                    <Button
                      key={o}
                      variant={o === "printed" ? "default" : "outline"}
                      data-testid={`printer-probe-answer-${o}`}
                      onClick={() => answer(o)}
                    >
                      {t(`printer_probe.answer_${o}`)}
                    </Button>
                  ))}
                </div>
              </>
            )}

            {run.phase === "send_failed" && (
              <>
                <p className="text-sm text-destructive">
                  {t("printer_probe.send_failed")}: {run.error}
                </p>
                <Button
                  data-testid="printer-probe-continue"
                  onClick={() => {
                    const results = [
                      ...run.results,
                      {
                        id: current.id,
                        outcome: "send_error" as const,
                        detail: run.error,
                      },
                    ];
                    advance(results);
                  }}
                >
                  {t("printer_probe.continue")}
                </Button>
              </>
            )}

            {run.phase === "power_cycle" && (
              <>
                <p className="text-sm">{t("printer_probe.power_cycle")}</p>
                <Button
                  data-testid="printer-probe-continue"
                  onClick={() => advance(run.results)}
                >
                  {t("printer_probe.continue")}
                </Button>
              </>
            )}

            <Button variant="outline" size="sm" onClick={stop}>
              {t("printer_probe.stop")}
            </Button>
          </CardContent>
        </Card>
      )}

      {run?.phase === "done" && printer && (
        <Card data-testid="printer-probe-summary">
          <CardHeader>
            <CardTitle className="text-base">
              {t("printer_probe.results")}
            </CardTitle>
          </CardHeader>
          <CardContent className="space-y-3">
            <p className="text-sm font-medium">
              {worked.length > 0
                ? t("printer_probe.worked", {
                    tags: worked
                      .map((r) => PROBE_TESTS.find((x) => x.id === r.id)?.tag)
                      .join(", "),
                  })
                : t("printer_probe.none_worked")}
            </p>
            {worked.length > 0 && (
              <p className="text-sm text-muted-foreground">
                {t("printer_probe.apply_hint")}
              </p>
            )}
            <pre className="overflow-x-auto whitespace-pre-wrap rounded-md border bg-muted p-2 font-mono text-xs">
              {summaryText}
            </pre>
            <div className="flex flex-wrap gap-2">
              <Button variant="outline" onClick={() => void copy()}>
                {copied ? t("printer_probe.copied") : t("printer_probe.copy")}
              </Button>
              <Button onClick={reset}>{t("printer_probe.again")}</Button>
            </div>
          </CardContent>
        </Card>
      )}
    </div>
  );
}
