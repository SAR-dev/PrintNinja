import { lazy, Suspense, useState, useEffect } from "react";
import { agent } from "@/lib/agent/commands";
import {
  BrowserRouter,
  Routes,
  Route,
  Navigate,
  useSearchParams,
  useNavigate,
  useLocation,
} from "react-router-dom";
import { AuthGate } from "./components/AuthGate";
import { ErrorBoundary, RouteErrorFallback } from "./components/ErrorBoundary";
import { Layout } from "./components/Layout";
import { Onboarding } from "./components/Onboarding";
import { PageLoading } from "./components/PageLoading";
// Each page is its own chunk: the app opens on a single route, and the
// rest (designer canvas, print flow, template management) should not
// block first paint — on a phone, or a desktop cold start.
const DesignerPage = lazy(() =>
  import("./pages/Designer").then((m) => ({ default: m.DesignerPage })),
);
const PrintPage = lazy(() =>
  import("./pages/Print").then((m) => ({ default: m.PrintPage })),
);
const PrinterSetupPage = lazy(() =>
  import("./pages/PrinterSetup").then((m) => ({
    default: m.PrinterSetupPage,
  })),
);
const HistoryPage = lazy(() =>
  import("./pages/History").then((m) => ({ default: m.HistoryPage })),
);
const AutomationPage = lazy(() =>
  import("./pages/Automation").then((m) => ({ default: m.AutomationPage })),
);
const DevicesPage = lazy(() =>
  import("./pages/Devices").then((m) => ({ default: m.DevicesPage })),
);
const SettingsPage = lazy(() =>
  import("./pages/Settings").then((m) => ({ default: m.SettingsPage })),
);
const PrinterProbePage = lazy(() =>
  import("./pages/PrinterProbe").then((m) => ({ default: m.PrinterProbePage })),
);
const RawConsolePage = lazy(() =>
  import("./pages/RawConsole").then((m) => ({ default: m.RawConsolePage })),
);
const TemplatesPage = lazy(() =>
  import("./pages/Templates").then((m) => ({ default: m.TemplatesPage })),
);
import { diagnostics } from "./lib/diagnostics";
import { useDeveloperTools } from "./lib/devtools";
import { DeepLinkListener } from "./lib/deeplink";
import { startOnPrint } from "./lib/shell/startRoute";
import { notifyInfo } from "./lib/notify";
import i18n from "./lib/i18n";
import { PairingGate } from "./components/PairingGate";

// Reference page for shared components. Not bundled into production builds.
const UiKitPage = import.meta.env.DEV
  ? lazy(() => import("./pages/UiKit"))
  : null;

/** Nothing renders until there is a session the server accepts. */
export default function App() {
  return (
    <AuthGate>
      <AppContent />
    </AuthGate>
  );
}

/**
 * The API tab left Settings for the Automation page. Old links and
 * bookmarks to `/settings?section=api` keep working by redirecting.
 */
export function SettingsRoute() {
  const [params] = useSearchParams();
  if (params.get("section") === "api") {
    return <Navigate to="/automation" replace />;
  }
  return <SettingsPage />;
}

/**
 * The Phones tab left the Automation page for the Devices page. Old
 * links and bookmarks to `/automation?tab=phones` keep working by
 * redirecting.
 */
export function AutomationRoute() {
  const [params] = useSearchParams();
  if (params.get("tab") === "phones") {
    // Palette deep links (`&field=`) keep their flash target.
    const next = new URLSearchParams(params);
    next.delete("tab");
    return <Navigate to={`/devices${next.size ? `?${next}` : ""}`} replace />;
  }
  return <AutomationPage />;
}

/**
 * The raw console is a developer tool: the route only exists while the
 * Developer tools toggle (Settings → Diagnostics) is on, so a bookmark
 * with the toggle off just lands on the normal start page.
 */
function RawConsoleRoute() {
  const on = useDeveloperTools();
  if (!on) return <Navigate to="/" replace />;
  return <RawConsolePage />;
}

function PrinterProbeRoute() {
  const on = useDeveloperTools();
  if (!on) return <Navigate to="/" replace />;
  return <PrinterProbePage />;
}

/**
 * Pairing lives on its own route instead of replacing the app: an
 * unpaired phone can browse everything, and printing works for
 * thermal printers as-is — only a PDF printer (or Print via PC)
 * points here. After the pair, back to wherever the person came from.
 */
function PairRoute() {
  const navigate = useNavigate();
  const location = useLocation();
  const returnTo =
    (location.state as { returnTo?: string } | null)?.returnTo ?? "/print";
  return <PairingGate onPaired={() => navigate(returnTo, { replace: true })} />;
}

/**
 * The router, started on the Print page. The address is rewritten before
 * `BrowserRouter` reads it (a `useState` initializer runs once, during this
 * component's first render and so before its child's), which is why the
 * Designer at "/" never flashes on the way to Print.
 */
export function AppRouter({ children }: { children: React.ReactNode }) {
  useState(startOnPrint);
  return <BrowserRouter>{children}</BrowserRouter>;
}

/**
 * The page inside the shell. A boundary here keeps the navigation (the
 * Layout around it) alive when a page crashes, and the key remounts it
 * on every navigation, so a broken page always lets the person leave.
 */
function AppRoutes() {
  const location = useLocation();
  return (
    <ErrorBoundary
      key={location.pathname}
      context="page crash"
      fallback={(error, reset) => (
        <RouteErrorFallback error={error} onRetry={reset} />
      )}
    >
      <Suspense fallback={<PageLoading />}>
        <Routes>
          <Route path="/" element={<DesignerPage />} />
          <Route path="/template/:id" element={<DesignerPage />} />
          <Route path="/templates" element={<TemplatesPage />} />
          <Route path="/print" element={<PrintPage />} />
          <Route path="/pair" element={<PairRoute />} />
          <Route path="/printers" element={<PrinterSetupPage />} />
          <Route path="/history" element={<HistoryPage />} />
          <Route path="/automation" element={<AutomationRoute />} />
          <Route path="/devices" element={<DevicesPage />} />
          <Route
            path="/api-explorer"
            element={<Navigate to="/automation?tab=explorer" replace />}
          />
          <Route path="/settings" element={<SettingsRoute />} />
          <Route path="/raw-console" element={<RawConsoleRoute />} />
          <Route path="/printer-probe" element={<PrinterProbeRoute />} />
          {UiKitPage && (
            <Route
              path="/__ui"
              element={
                <Suspense fallback={<PageLoading />}>
                  <UiKitPage />
                </Suspense>
              }
            />
          )}
          <Route path="*" element={<Navigate to="/" replace />} />
        </Routes>
      </Suspense>
    </ErrorBoundary>
  );
}

function AppContent() {
  const [onboardingComplete, setOnboardingComplete] = useState<boolean | null>(
    () => {
      try {
        return (
          localStorage.getItem("printninja-onboarding-complete") === "true"
        );
      } catch {
        return null;
      }
    },
  );
  const [checking, setChecking] = useState(true);

  useEffect(() => {
    diagnostics.info("App started", { platform: navigator.platform });
    // Android only: keep the print queue alive after the app is swiped
    // away. No-op everywhere else; failures are best-effort (the
    // service also starts from the native plugin load).
    void import("@/lib/android/background")
      .then(async (m) => {
        if (!(await m.ensureBackgroundService())) return;
        // Opening the app boots the Rust queue worker again, so any
        // jobs still queued — e.g. left behind after Android killed
        // the process and only restarted the background service —
        // will drain from here. Say so once, so the reopen is
        // visibly what resumes printing.
        const jobs = await agent("list_jobs", {}).catch(() => []);
        const queued = jobs.filter((j) => j.status === "queued").length;
        if (queued > 0) {
          notifyInfo(i18n.t("shell.resuming_queued", { count: queued }), {
            id: "queue-resumed",
          });
        }
      })
      .catch(() => {});
  }, []);

  // DB is source of truth, localStorage is cache. Wait for DB before deciding
  // to avoid flashing onboarding on every reload.
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const v = await agent("get_setting", { key: "onboarding_done" }).catch(
          () => null,
        );
        if (cancelled) return;
        if (v === "true") {
          try {
            localStorage.setItem("printninja-onboarding-complete", "true");
          } catch {}
          setOnboardingComplete(true);
        } else if (v === "false" || v === null) {
          // DB says not done — respect it even if localStorage says true (reinstall/cleared DB)
          const lsDone = (() => {
            try {
              return (
                localStorage.getItem("printninja-onboarding-complete") ===
                "true"
              );
            } catch {
              return false;
            }
          })();
          if (lsDone && v === null) {
            // DB cleared but LS says done — reinstall, clear LS and re-show
            try {
              localStorage.removeItem("printninja-onboarding-complete");
            } catch {}
            setOnboardingComplete(false);
          } else if (lsDone && v === "false") {
            try {
              localStorage.removeItem("printninja-onboarding-complete");
            } catch {}
            setOnboardingComplete(false);
          } else if (!lsDone) {
            setOnboardingComplete(false);
            diagnostics.info("First run detected, showing onboarding");
          }
        }
      } catch {
        // Web mode: rely on localStorage only
        const lsDone = (() => {
          try {
            return (
              localStorage.getItem("printninja-onboarding-complete") === "true"
            );
          } catch {
            return false;
          }
        })();
        setOnboardingComplete(lsDone);
        if (!lsDone) diagnostics.info("First run detected, showing onboarding");
      } finally {
        if (!cancelled) setChecking(false);
      }
    })();
    // Also handle case where invoke never resolves (web mode) — fall back
    // to the localStorage flag so a completed user is not shown onboarding.
    const timer = setTimeout(() => {
      if (cancelled) return;
      setOnboardingComplete((value) => {
        if (value !== null) return value;
        try {
          return (
            localStorage.getItem("printninja-onboarding-complete") === "true"
          );
        } catch {
          return false;
        }
      });
      setChecking(false);
    }, 600);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, []);

  // After onboarding the app opens straight in. An unpaired phone
  // prints straight to thermal printers (PLAN §4); /pair is reached
  // from the Print page when a PDF printer is chosen (or from
  // Settings), and it returns to where the person came from.

  const handleOnboardingComplete = async (destination?: string) => {
    try {
      localStorage.setItem("printninja-onboarding-complete", "true");
    } catch {}
    try {
      await agent("set_setting", {
        key: "onboarding_done",
        value: "true",
      }).catch(() => {});
    } catch {}
    // The router has not mounted yet, so set the starting address before it does.
    if (destination) window.history.replaceState(null, "", destination);
    setOnboardingComplete(true);
    diagnostics.info("Onboarding completed");
  };

  if (checking && onboardingComplete === null) {
    return (
      <div className="min-h-dvh-safe flex items-center justify-center bg-background">
        <div className="h-6 w-6 border-2 border-primary border-t-transparent rounded-full animate-spin" />
      </div>
    );
  }
  if (!onboardingComplete) {
    return <Onboarding onComplete={handleOnboardingComplete} />;
  }

  return (
    <AppRouter>
      {/* printninja:// links: mounted inside the router — it navigates. */}
      <DeepLinkListener />
      <Layout>
        <AppRoutes />
      </Layout>
    </AppRouter>
  );
}
