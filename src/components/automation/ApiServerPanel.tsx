import { useCallback, useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { notifySuccess, notifyError } from "@/lib/notify";
import { isAndroidBackground } from "@/components/BackgroundAndroid";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { agent } from "@/lib/agent/commands";
import type { ApiStatus } from "@/lib/agent/types";
import {
  startApiServer,
  stopApiServer,
  useApiStatusChanged,
} from "@/lib/apiServer";
import { openExternalUrl } from "@/lib/appUpdate";
import { describeError } from "@/lib/errors";
import { isWebMode, readSetting, writeSetting } from "@/lib/settings";
import { getServiceUrl } from "@/lib/share/client";
import { defaultServiceUrl, normalizeServiceUrl } from "@/lib/share/session";

/**
 * The one place that owns the local API server: status, port, LAN
 * access, autostart, start and stop. The Explorer only reads the status
 * and sends requests; it never starts or stops anything.
 */
export function ApiServerPanel({
  onOpenExplorer,
}: {
  onOpenExplorer: () => void;
}) {
  const { t } = useTranslation();
  const [apiPort, setApiPort] = useState("17717");
  const [lanAccess, setLanAccess] = useState(false);
  const [apiAutostart, setApiAutostart] = useState(false);
  const [apiStatus, setApiStatus] = useState<ApiStatus | null>(null);
  const [starting, setStarting] = useState(false);

  const loadApiStatus = useCallback(async () => {
    if (isWebMode()) {
      const port = await readSetting("api_port");
      setApiStatus({
        running: false,
        address: "127.0.0.1",
        port: Number(port) || 17717,
        lan_access: false,
      });
      return;
    }
    try {
      const s = await agent("get_api_status", {});
      setApiStatus(s);
      // A running server was started with these values (possibly from
      // another screen, e.g. Phones → "Let phones print through this PC"), so the inputs show
      // what is actually live instead of what this page loaded earlier.
      if (s.running) {
        setApiPort(String(s.port));
        setLanAccess(s.lan_access);
      }
    } catch {
      /* backend unavailable */
    }
  }, []);
  useApiStatusChanged(loadApiStatus);

  useEffect(() => {
    void loadApiStatus();
    (async () => {
      const [port, lan, autostart] = await Promise.all([
        readSetting("api_port"),
        readSetting("api_lan_access"),
        readSetting("api_autostart"),
      ]);
      if (port) setApiPort(port);
      if (lan) setLanAccess(lan === "true");
      if (autostart) setApiAutostart(autostart === "true");
    })();
  }, [loadApiStatus]);

  const startApi = async () => {
    setStarting(true);
    try {
      const addr = await startApiServer(Number(apiPort), lanAccess);
      notifySuccess(t("settings_page.toast_api_up", { addr }));
      await writeSetting("api_port", apiPort);
      await writeSetting("api_lan_access", String(lanAccess));
      await loadApiStatus();
    } catch (e) {
      notifyError(
        t("settings_page.toast_api_start_failed", { error: describeError(e) }),
      );
    } finally {
      setStarting(false);
    }
  };

  const stopApi = async () => {
    try {
      await stopApiServer();
      notifySuccess(t("settings_page.toast_api_down"));
      await loadApiStatus();
    } catch (e) {
      notifyError(
        t("settings_page.toast_api_stop_failed", { error: describeError(e) }),
      );
    }
  };

  /** The share switch lives with the phones it governs (DevicesCard):
   * this panel stages nothing — Start binds whatever the bind switch
   * says, and sharing is toggled live from the Devices page. */

  /** Opens the share service's demo page — a plain-HTML mirror of the
   * Print page that drives this very API server from a browser. Only
   * offered while the server runs, since a stopped server has nothing
   * for the page to talk to. */
  const openDemoPage = async () => {
    const url = (await getServiceUrl()) ?? defaultServiceUrl();
    if (!url) {
      notifyError(t("automation.demo_no_service"));
      return;
    }
    // The API only answers browsers from the demo page's own origin. A
    // build-time default address is never saved as the service URL, so
    // the server would not know it: record the origin we are about to
    // open. The server reads this on every request, no restart needed.
    const origin = normalizeServiceUrl(url);
    if (origin) await writeSetting("api_demo_origin", origin);
    await openExternalUrl(`${url}/demo/print.html`);
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle className="text-base">
          {t("automation.server_title")}
        </CardTitle>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="flex items-center justify-between p-3 rounded-md border">
          <div>
            <p className="text-sm font-medium">{t("common.status")}</p>
            <p className="text-xs text-muted-foreground">
              {apiStatus?.running
                ? `${apiStatus.address}:${apiStatus.port}`
                : t("automation.port_line", { port: apiPort })}
            </p>
          </div>
          <Badge variant={apiStatus?.running ? "success" : "secondary"}>
            {apiStatus?.running
              ? t("automation.status_running")
              : t("automation.status_disabled")}
          </Badge>
        </div>

        {/* Android only: the server outlives the app here, and
                      the foreground notification is what proves it. */}
        {isAndroidBackground() && apiStatus?.running && (
          <div
            data-testid="settings-api-background"
            className="rounded-md border border-success/30 bg-success-soft px-3 py-2 text-xs text-success"
          >
            {t("settings_page.api_background_hint")}
          </div>
        )}

        <div className="space-y-1">
          <Label htmlFor="api-port">{t("settings_page.api_port")}</Label>
          <Input
            id="api-port"
            data-testid="settings-api-port"
            type="number"
            min="1"
            max="65535"
            value={apiPort}
            onChange={(e) => setApiPort(e.target.value)}
            disabled={apiStatus?.running}
          />
        </div>

        <div className="flex items-center justify-end">
          {apiStatus?.running ? (
            <Button variant="destructive" onClick={stopApi}>
              {t("settings_page.api_stop")}
            </Button>
          ) : (
            <Button onClick={startApi} disabled={starting}>
              {starting
                ? t("settings_page.api_starting")
                : t("settings_page.api_start")}
            </Button>
          )}
        </div>

        {/* Network exposure and startup sit in plain view: LAN access is the
            one switch here that raises a red alert in the top bar. */}
        <section
          aria-labelledby="api-network-title"
          className="space-y-3 border-t pt-4"
        >
          <h3 id="api-network-title" className="text-sm font-medium">
            {t("automation.network_title")}
          </h3>
          <div className="flex items-center gap-2">
            <Switch
              id="lan-access"
              data-testid="automation-lan-switch"
              checked={lanAccess}
              disabled={apiStatus?.running}
              onCheckedChange={(v) => {
                setLanAccess(v);
                writeSetting("api_lan_access", String(v));
              }}
            />
            <Label htmlFor="lan-access">{t("settings_page.api_lan")}</Label>
          </div>
          <p className="-mt-1 text-xs text-muted-foreground">
            {t("settings_page.api_advanced_bind_hint")}
          </p>
          <p className="text-xs text-muted-foreground">
            <Link
              to="/settings?section=data"
              className="underline underline-offset-2"
            >
              {t("automation.network_domains_link")}
            </Link>
          </p>

          <div className="flex items-center gap-2">
            <Switch
              id="api-autostart"
              checked={apiAutostart}
              onCheckedChange={(v) => {
                setApiAutostart(v);
                writeSetting("api_autostart", String(v));
              }}
            />
            <Label htmlFor="api-autostart">
              {t("settings_page.api_autostart")}
            </Label>
          </div>
          <p className="-mt-1 text-xs text-muted-foreground">
            {t("settings_page.api_autostart_hint")}
          </p>
        </section>

        <div className="flex flex-col gap-2">
          {apiStatus?.running && (
            <Button
              variant="outline"
              data-testid="automation-open-demo"
              onClick={() => void openDemoPage()}
            >
              {t("automation.demo_open")}
            </Button>
          )}
          <Button variant="outline" onClick={onOpenExplorer}>
            {t("automation.open_explorer")}
          </Button>
        </div>
      </CardContent>
    </Card>
  );
}
