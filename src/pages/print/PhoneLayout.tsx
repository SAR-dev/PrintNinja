import type { Binarization } from "@/lib/render/thermalPreview";
import { PhonePrintFlow } from "@/components/print/PhonePrintFlow";
import type { TemplateListRow } from "@/lib/templates/listTemplates";
import type { PrintPagePrinter } from "@/lib/hooks/useSystemPrinters";
import type { LabelPreview } from "@/lib/agent/types";
import type {
  RenderPair,
  PcPrinterInfo,
  PcTemplateInfo,
} from "@/lib/agent/types";
import type { PaperKey } from "@/lib/paperPresets";

/**
 * The phone's single-column print flow (PhonePrintFlow, PLAN §6) from the
 * same handlers and derived values as the desktop form, plus the shared
 * paper-size dialog.
 */
export function PhoneLayout({
  viaPc,
  viaPcPair,
  pcUnpaired,
  pairs,
  pcPrinters,
  pcCached,
  pcFailed,
  pcTemplates,
  pcTemplate,
  changePcTemplate,
  changeTemplate,
  pcTemplatesCached,
  printedVia,
  remoteCode,
  pickViaPcDevice,
  setViaPc,
  printers,
  labelOnly,
  templates,
  onPrinterChange,
  loadPrinters,
  refreshingPrinters,
  previewPages,
  scenePreviews,
  previewError,
  previewNotice,
  previewTemplate,
  designW,
  designH,
  effPaperW,
  effPaperH,
  previewPaperW,
  previewPaperH,
  paperPreset,
  paperNotice,
  thermalWarning,
  readabilityWarning,
  binarization,
  canPrint,
  blocker,
  handlePrint,
  handleSyncTemplates,
  handleSpikeTest,
  paperSizeDialog,
}: {
  viaPc: boolean;
  viaPcPair: RenderPair | null;
  pcUnpaired: boolean;
  pairs: RenderPair[];
  pcPrinters: PcPrinterInfo[];
  pcCached: boolean;
  pcFailed: boolean;
  pcTemplates: PcTemplateInfo[];
  pcTemplate: string;
  changePcTemplate: (serverId: string) => void;
  changeTemplate: (id: string) => void;
  pcTemplatesCached: boolean;
  printedVia: string | null;
  remoteCode: string | null;
  pickViaPcDevice: (id: string) => Promise<void>;
  setViaPc: (viaPc: boolean) => void;
  /** The printer choices: all printers for an HTML template, only
   * saved label printers for a scene one. */
  printers: PrintPagePrinter[];
  /** True when the list is the scene track's filtered one — its empty
   * state names the missing saved label printers specifically. */
  labelOnly: boolean;
  templates: TemplateListRow[];
  onPrinterChange: (name: string) => void;
  loadPrinters: () => void;
  refreshingPrinters: boolean;
  previewPages: string[];
  /** The scene track's prepared preview (1-bit sheets), or null for
   * the html track and while nothing is prepared. */
  scenePreviews: LabelPreview[] | null;
  previewError: string;
  previewNotice: string;
  previewTemplate: TemplateListRow | undefined;
  designW: number;
  designH: number;
  effPaperW: number;
  effPaperH: number;
  previewPaperW: number;
  previewPaperH: number;
  paperPreset: PaperKey;
  paperNotice: React.ReactNode;
  thermalWarning: string;
  readabilityWarning: string;
  binarization: Binarization | null;
  canPrint: boolean;
  blocker: string;
  handlePrint: (retry?: boolean) => void;
  handleSyncTemplates: () => void;
  handleSpikeTest: () => void;
  paperSizeDialog: React.ReactNode;
}) {
  return (
    <>
      <PhonePrintFlow
        viaPc={viaPc}
        viaPcPair={viaPcPair}
        pcUnpaired={pcUnpaired}
        pairs={pairs}
        pcPrinters={pcPrinters}
        pcCached={pcCached}
        pcFailed={pcFailed}
        pcTemplates={pcTemplates}
        pcTemplate={pcTemplate}
        onPcTemplateChange={changePcTemplate}
        onTemplateChange={changeTemplate}
        pcTemplatesCached={pcTemplatesCached}
        printedVia={printedVia}
        remoteCode={remoteCode}
        onPickViaPcDevice={pickViaPcDevice}
        onExitViaPc={() => setViaPc(false)}
        printers={printers}
        labelOnly={labelOnly}
        templates={templates}
        onPrinterChange={onPrinterChange}
        onRefreshPrinters={() => void loadPrinters()}
        refreshingPrinters={refreshingPrinters}
        previewPages={previewPages}
        scenePreviews={scenePreviews}
        previewError={previewError}
        previewNotice={previewNotice}
        previewTemplate={previewTemplate}
        designW={designW}
        designH={designH}
        effPaperW={effPaperW}
        effPaperH={effPaperH}
        previewPaperW={previewPaperW}
        previewPaperH={previewPaperH}
        paperPreset={paperPreset}
        paperNotice={paperNotice}
        thermalWarning={thermalWarning}
        readabilityWarning={readabilityWarning}
        binarization={binarization}
        canPrint={canPrint}
        blocker={blocker}
        onPrint={() => void handlePrint(false)}
        onRetry={() => void handlePrint(true)}
        onSyncTemplates={handleSyncTemplates}
        onSpikeTest={handleSpikeTest}
      />
      {paperSizeDialog}
    </>
  );
}
