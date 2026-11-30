import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { notifyError } from "@/lib/notify";
import { describeError } from "@/lib/errors";
import { isAndroid } from "@/lib/platform";
import { useSettingChanged } from "@/lib/hooks/useSettingChanged";
import { isPrintViaPc, PRINT_VIA_PC_KEY } from "@/lib/printViaPc";
import {
  isRenderDocsOnPhone,
  RENDER_DOCS_ON_PHONE_KEY,
  setRenderDocsOnPhone,
} from "@/lib/renderDocsOnPhone";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";

/**
 * Devices page (/devices, Android only): "Render documents on this phone".
 *
 * On, document templates (HTML → PDF) are prepared by this phone's own
 * browser instead of a paired PC, so a phone with a network printer prints
 * documents with no PC nearby. Off keeps today's behaviour. The phone's
 * browser runs the layout's scripts, so long documents continue onto more
 * pages; its fonts and spacing can differ a little from a PC's, and the card
 * says so right under the switch. While "Print via PC" is on the job runs on
 * the PC anyway, and the card says so.
 */
export function RenderDocsOnPhoneCard() {
  const { t } = useTranslation();
  const [on, setOn] = useState(false);
  const [viaPc, setViaPc] = useState(false);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const [flag, via] = await Promise.all([
        isRenderDocsOnPhone(),
        isPrintViaPc(),
      ]);
      setOn(flag);
      setViaPc(via);
    } catch {
      /* backend unavailable */
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // The Print via PC card writes its own flag; keep the note in step.
  useSettingChanged([RENDER_DOCS_ON_PHONE_KEY, PRINT_VIA_PC_KEY], () => {
    void load();
  });

  if (!isAndroid()) return null;

  const flip = async (next: boolean) => {
    setBusy(true);
    try {
      await setRenderDocsOnPhone(next);
      setOn(next);
    } catch (e) {
      notifyError(describeError(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle className="text-base">
          {t("settings_page.render_docs_title")}
        </CardTitle>
        <p className="text-xs text-muted-foreground">
          {t("settings_page.render_docs_hint")}
        </p>
      </CardHeader>
      <CardContent className="space-y-3">
        <div className="flex items-center justify-between gap-2">
          <Label htmlFor="render-docs-switch">
            {t("settings_page.render_docs_switch")}
          </Label>
          <Switch
            id="render-docs-switch"
            data-testid="render-docs-switch"
            checked={on}
            disabled={busy}
            onCheckedChange={(v) => void flip(v)}
          />
        </div>
        <p
          data-testid="render-docs-limits"
          className="text-xs text-muted-foreground"
        >
          {t("settings_page.render_docs_limits")}
        </p>
        {on && viaPc && (
          <p
            data-testid="render-docs-via-pc"
            className="text-xs text-muted-foreground"
          >
            {t("settings_page.render_docs_via_pc")}
          </p>
        )}
      </CardContent>
    </Card>
  );
}
