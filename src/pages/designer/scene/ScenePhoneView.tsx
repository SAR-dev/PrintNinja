/**
 * The label track's phone view: read-only like the document viewer, with
 * the same section picker — Preview / Sample data / README. Editing happens
 * on a computer; the one phone edit is the sample data.
 */
import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { InfoNotice } from "@/components/InfoNotice";
import { MarkdownPreview } from "@/components/ReadmeEditor";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  elementLabel,
  firstRecordOf,
  getAt,
  pageDims,
  type Selection,
} from "@/lib/scene/editor-model";
import type { Element, Template } from "@/lib/scene/schema";
import { SceneCanvas } from "./SceneCanvas";
import { SwitchRow } from "./Fields";

interface Props {
  template: Template;
  templateName: string;
  sampleJson: string;
  samplePanel: ReactNode;
  readme: string;
  dpi: number | null;
  dirty: boolean;
  onSave: () => void;
  canSave: boolean;
  /** When present, the phone may edit a selected element's value. */
  onUpdateSelected?: (fn: (el: Element) => Element) => void;
  selection?: Selection | null;
  onSelect?: (selection: Selection | null) => void;
  readOnly?: boolean;
}

type Section = "preview" | "sample" | "edit" | "readme";

/** The phone's read-only label viewer, matching the document viewer's shell. */
export function ScenePhoneView({
  template,
  templateName,
  sampleJson,
  samplePanel,
  readme,
  dpi,
  dirty,
  onSave,
  canSave,
  onUpdateSelected,
  selection,
  onSelect,
  readOnly,
}: Props) {
  const { t } = useTranslation();
  // Preview starts with sample values filled in; the switch shows the
  // raw template fields so you can see where each value comes from.
  const [showSample, setShowSample] = useState(true);
  const [section, setSection] = useState<Section>(() => {
    const requested = new URLSearchParams(window.location.search).get(
      "section",
    );
    const sections: Section[] = ["preview", "sample", "edit", "readme"];
    return sections.find((s) => s === requested) ?? "preview";
  });
  // `?element=N` preselects a top-level element (deep links/screenshots).
  const [localSelection, setLocalSelection] = useState<Selection | null>(() => {
    const raw = new URLSearchParams(window.location.search).get("element");
    const index = raw === null ? NaN : Number(raw);
    return Number.isInteger(index) && index >= 0 ? { path: [index] } : null;
  });
  const activeSelection = selection ?? localSelection;
  const select = (next: Selection | null) => {
    setLocalSelection(next);
    onSelect?.(next);
  };
  const record = useMemo(() => firstRecordOf(sampleJson), [sampleJson]);
  const { w, h } = pageDims(template.media);
  const selected = activeSelection
    ? getAt(template, activeSelection.path)
    : undefined;
  const canEdit = !!onUpdateSelected && !readOnly;
  const setSelectedValue = (value: string) => {
    if (!onUpdateSelected) return;
    onUpdateSelected((el) => {
      if (el.type === "text") return { ...el, content: value };
      if (el.type === "barcode" || el.type === "qr") return { ...el, value };
      return el;
    });
  };

  return (
    <div className="space-y-4">
      <InfoNotice id="designer.viewer_notice">
        {t("designer.viewer_notice")}
      </InfoNotice>
      <Select value={section} onValueChange={(v) => setSection(v as Section)}>
        <SelectTrigger
          data-testid="scene-phone-sections"
          aria-label={t("designer.viewer_section_aria")}
          className="w-full"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="preview">
            {t("designer.viewer_preview")}
          </SelectItem>
          <SelectItem value="sample">{t("designer.sampleData")}</SelectItem>
          {canEdit && (
            <SelectItem value="edit">{t("scene.phone_edit")}</SelectItem>
          )}
          <SelectItem value="readme">README</SelectItem>
        </SelectContent>
      </Select>

      {section === "preview" && (
        <div role="region" aria-label={t("designer.viewer_preview_title")}>
          <Card>
            <CardContent className="flex flex-col gap-3 pt-5">
              <p className="text-sm font-medium">{templateName}</p>
              <p className="text-xs text-muted-foreground">
                {w} × {h} mm
                {dirty ? ` · ${t("scene.unsaved")}` : ""}
              </p>
              <SwitchRow
                label={
                  showSample
                    ? t("scene.show_sample_data")
                    : t("scene.show_fields")
                }
                checked={showSample}
                onCheckedChange={setShowSample}
              />
              <SceneCanvas
                template={template}
                selection={null}
                onSelect={() => undefined}
                record={record}
                showSample={showSample}
                dpi={dpi}
              />
            </CardContent>
          </Card>
        </div>
      )}
      {section === "sample" && (
        <div className="space-y-4">
          <Card>
            <CardContent className="pt-5">
              <div className="viewer-sample space-y-4">{samplePanel}</div>
            </CardContent>
          </Card>
          <div className="sticky bottom-0 z-10 -mx-4 border-t bg-background/95 px-4 py-3 backdrop-blur">
            <Button className="w-full" onClick={onSave} disabled={!canSave}>
              {t("common.save")}
            </Button>
          </div>
        </div>
      )}
      {section === "edit" && canEdit && (
        <div className="space-y-4">
          <Card>
            <CardContent className="pt-5">
              <p className="text-xs text-muted-foreground">
                {t("scene.phone_edit_hint")}
              </p>
              <div className="mt-3 space-y-2">
                {template.elements.map((el, i) => (
                  <button
                    key={i}
                    type="button"
                    className={`w-full rounded-md border px-3 py-2 text-left text-sm ${
                      activeSelection?.path.length === 1 &&
                      activeSelection.path[0] === i
                        ? "border-foreground bg-accent"
                        : "border-border"
                    }`}
                    onClick={() => select({ path: [i] })}
                  >
                    {elementLabel(el)}
                  </button>
                ))}
              </div>
            </CardContent>
          </Card>
          {selected &&
          selected.type !== "image" &&
          selected.type !== "line" &&
          selected.type !== "rect" &&
          selected.type !== "frame" &&
          selected.type !== "group" ? (
            <Card>
              <CardContent className="pt-5">
                <label className="block space-y-2">
                  <span className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                    {t("scene.phone_edit_value")}
                  </span>
                  {selected.type === "text" ? (
                    <textarea
                      data-testid="designer-phone-element-value"
                      className="w-full rounded-md border border-input bg-background p-3 text-sm"
                      rows={3}
                      value={selected.content}
                      onChange={(e) => setSelectedValue(e.target.value)}
                    />
                  ) : (
                    <input
                      data-testid="designer-phone-element-value"
                      className="w-full rounded-md border border-input bg-background p-3 text-sm"
                      value={selected.value}
                      onChange={(e) => setSelectedValue(e.target.value)}
                    />
                  )}
                </label>
              </CardContent>
            </Card>
          ) : (
            <p className="text-sm text-muted-foreground">
              {selected
                ? t("scene.phone_edit_no_value")
                : t("scene.phone_edit_pick")}
            </p>
          )}
          <div className="sticky bottom-0 z-10 -mx-4 border-t bg-background/95 px-4 py-3 backdrop-blur">
            <Button className="w-full" onClick={onSave} disabled={!canSave}>
              {t("common.save")}
            </Button>
          </div>
        </div>
      )}

      {section === "readme" && (
        <Card className="overflow-hidden">
          <CardContent className="p-0">
            <div className="px-6 py-5">
              <MarkdownPreview
                text={readme}
                emptyHint={t("readme.empty_hint")}
              />
            </div>
          </CardContent>
        </Card>
      )}
    </div>
  );
}
