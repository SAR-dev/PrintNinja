import type {
  ChangePage,
  SyncChange,
  SyncDelete,
  SyncQuery,
} from "../../domain/syncPorts.js";
import type { DbClient } from "./client.js";
import { toTemplateView, type PrismaTemplate } from "./views.js";

/**
 * Change tracking reads (REFACTORING.md section 7). One user's writes
 * commit in the order their sequence numbers were handed out (the
 * user_sync row lock), so a reader with a cursor never skips a record:
 * rows carry the number, and the number only moves forward.
 */
/**
 * Next cursor for a page. Normally the last emitted change's sequence;
 * but when every row on the page was filtered out (e.g. a saved mirror
 * whose template was unpublished), there is no emitted change. Advance
 * past the smallest consumed sequence anyway, otherwise the client
 * re-asks the same cursor forever.
 */
export function syncNextCursor(
  cursor: bigint,
  emitted: bigint[],
  consumed: bigint[],
): bigint {
  if (emitted.length > 0) return emitted[emitted.length - 1];
  let next: bigint | null = null;
  for (const seq of consumed) {
    if (seq > cursor && (next === null || seq < next)) next = seq;
  }
  return next ?? cursor;
}

export function createSyncRepository(db: DbClient) {
  return {
    async tombstoneFloor(userId: string): Promise<bigint> {
      const min = await db.tombstone.aggregate({
        where: { userId },
        _min: { seq: true },
      });
      return min._min.seq ?? 0n;
    },

    async readSince(
      userId: string,
      query: SyncQuery,
      byteBudget: number,
    ): Promise<ChangePage> {
      const wantTemplates = query.types.includes("template");
      const wantDatasets = query.types.includes("dataset");
      const wantProfiles = query.types.includes("profile");
      const wantSettings = query.types.includes("setting");
      const wantFonts = query.types.includes("font");
      const take = query.limit + 1;

      const [
        templates,
        saved,
        datasets,
        profiles,
        settings,
        fonts,
        tombstones,
      ] = await Promise.all([
        wantTemplates
          ? db.template.findMany({
              where: { ownerId: userId, changeSeq: { gt: query.cursor } },
              include: {
                owner: { select: { handle: true } },
                _count: { select: { versions: true } },
              },
              orderBy: [{ changeSeq: "asc" }],
              take,
            })
          : [],
        // Saved mirrors ride the saver's own stream: each save carries
        // the saver's sequence, stamped on save and on every author
        // edit or (re)publish. Unsave, unpublish and delete tombstone
        // instead, so this only ever emits published mirrors.
        wantTemplates
          ? db.savedTemplate.findMany({
              where: { userId, changeSeq: { gt: query.cursor } },
              orderBy: [{ changeSeq: "asc" }],
              take,
            })
          : [],
        wantDatasets
          ? db.sampleDataset.findMany({
              where: { ownerId: userId, changeSeq: { gt: query.cursor } },
              orderBy: [{ changeSeq: "asc" }],
              take,
            })
          : [],
        wantProfiles
          ? db.printerProfile.findMany({
              where: { ownerId: userId, changeSeq: { gt: query.cursor } },
              orderBy: [{ changeSeq: "asc" }],
              take,
            })
          : [],
        wantSettings
          ? db.userSetting.findMany({
              where: { userId, changeSeq: { gt: query.cursor } },
              orderBy: [{ changeSeq: "asc" }],
              take,
            })
          : [],
        wantFonts
          ? db.font.findMany({
              where: { ownerId: userId, changeSeq: { gt: query.cursor } },
              orderBy: [{ changeSeq: "asc" }],
              take,
            })
          : [],
        db.tombstone.findMany({
          where: {
            userId,
            seq: { gt: query.cursor },
            ...(query.types.length > 0 ? { entity: { in: query.types } } : {}),
          },
          orderBy: [{ seq: "asc" }],
          take,
        }),
      ]);

      // Per-stream overflow, decided before merging: each stream reads
      // limit+1, so a stream longer than limit has more rows beyond this
      // page. Judging the merged list instead (candidates.length > limit)
      // reported hasMore whenever two short streams added up past the
      // limit, even with every stream exhausted.
      const streamHasMore = [
        templates.length > query.limit,
        saved.length > query.limit,
        datasets.length > query.limit,
        profiles.length > query.limit,
        settings.length > query.limit,
        fonts.length > query.limit,
        tombstones.length > query.limit,
      ].some(Boolean);
      const cap = <T>(rows: T[]): T[] =>
        rows.length > query.limit ? rows.slice(0, query.limit) : rows;

      // The saved rows' templates, in one query: published mirrors of
      // other authors only. Unpublished, deleted, or own templates never
      // emit here — those states travel as tombstones (or need none).
      const savedById = new Map<string, PrismaTemplate>();
      {
        const ids = [...new Set(cap(saved).map((row) => row.templateId))];
        if (ids.length > 0) {
          const rows = await db.template.findMany({
            where: {
              id: { in: ids },
              publishedAt: { not: null },
              ownerId: { not: userId },
            },
            include: {
              owner: { select: { handle: true } },
              _count: { select: { versions: true } },
            },
          });
          for (const row of rows) savedById.set(row.id, row);
        }
      }

      type Candidate =
        | {
            seq: bigint;
            kind: "upsert";
            entity: "template";
            origin: "own" | "saved";
            template: PrismaTemplate;
          }
        | {
            seq: bigint;
            kind: "upsert";
            entity: "dataset";
            dataset: (typeof datasets)[number];
          }
        | {
            seq: bigint;
            kind: "upsert";
            entity: "profile";
            profile: (typeof profiles)[number];
          }
        | {
            seq: bigint;
            kind: "upsert";
            entity: "setting";
            setting: (typeof settings)[number];
          }
        | {
            seq: bigint;
            kind: "upsert";
            entity: "font";
            font: (typeof fonts)[number];
          }
        | { seq: bigint; kind: "delete"; entity: string; entityKey: string };
      const candidates: Candidate[] = [
        ...cap(templates).map((t) => ({
          seq: t.changeSeq,
          kind: "upsert" as const,
          entity: "template" as const,
          origin: "own" as const,
          template: t,
        })),
        ...cap(saved).flatMap((row) => {
          const template = savedById.get(row.templateId);
          return template
            ? [
                {
                  seq: row.changeSeq,
                  kind: "upsert" as const,
                  entity: "template" as const,
                  origin: "saved" as const,
                  template,
                },
              ]
            : [];
        }),
        ...cap(datasets).map((d) => ({
          seq: d.changeSeq,
          kind: "upsert" as const,
          entity: "dataset" as const,
          dataset: d,
        })),
        ...cap(profiles).map((p) => ({
          seq: p.changeSeq,
          kind: "upsert" as const,
          entity: "profile" as const,
          profile: p,
        })),
        ...cap(settings).map((s) => ({
          seq: s.changeSeq,
          kind: "upsert" as const,
          entity: "setting" as const,
          setting: s,
        })),
        ...cap(fonts).map((f) => ({
          seq: f.changeSeq,
          kind: "upsert" as const,
          entity: "font" as const,
          font: f,
        })),
        ...cap(tombstones).map((t) => ({
          seq: t.seq,
          kind: "delete" as const,
          entity: t.entity,
          entityKey: t.entityKey,
        })),
      ].sort((a, b) => (a.seq < b.seq ? -1 : a.seq > b.seq ? 1 : 0));

      const page = candidates.slice(0, query.limit);

      // Byte budget: stop before exceeding it, but never return an
      // empty page while rows remain (a single row always fits: the
      // largest template is far under the default 8 MiB).
      let used = 0;
      let kept = page.length;
      for (let i = 0; i < page.length; i += 1) {
        const size = estimateSize(page[i]);
        if (used + size > byteBudget && i > 0) {
          kept = i;
          break;
        }
        used += size;
      }
      const trimmed = page.slice(0, kept);
      const hasMore = streamHasMore || kept < page.length;
      const consumedSeqs = [
        ...templates.map((r) => r.changeSeq),
        ...saved.map((r) => r.changeSeq),
        ...datasets.map((r) => r.changeSeq),
        ...profiles.map((r) => r.changeSeq),
        ...settings.map((r) => r.changeSeq),
        ...fonts.map((r) => r.changeSeq),
        ...tombstones.map((r) => r.seq),
      ];

      const changes: SyncChange[] = [];
      // One grouped query for every template on the page: the per-row
      // aggregate used to cost a round trip per template.
      const templateIds = [
        ...new Set(
          trimmed.flatMap((candidate) =>
            candidate.kind === "upsert" && candidate.entity === "template"
              ? [candidate.template.id]
              : [],
          ),
        ),
      ];
      const headVersions =
        templateIds.length > 0
          ? await db.templateVersion.groupBy({
              by: ["templateId"],
              where: { templateId: { in: templateIds } },
              _max: { versionNo: true },
            })
          : [];
      const headByTemplate = new Map(
        headVersions.map((row) => [row.templateId, row._max.versionNo ?? 0]),
      );
      for (const candidate of trimmed) {
        if (candidate.kind === "delete") {
          changes.push({
            seq: candidate.seq,
            entity: candidate.entity as SyncDelete["entity"],
            entityKey: candidate.entityKey,
          } satisfies SyncChange);
          continue;
        }
        if (candidate.entity === "dataset") {
          const d = candidate.dataset;
          changes.push({
            seq: candidate.seq,
            entity: "dataset",
            data: {
              id: d.id,
              ownerId: d.ownerId,
              name: d.name,
              dataJson: d.dataJson,
              revision: d.revision,
              changeSeq: d.changeSeq,
              createdAt: d.createdAt,
              updatedAt: d.updatedAt,
            },
          });
          continue;
        }
        if (candidate.entity === "profile") {
          const p = candidate.profile;
          changes.push({
            seq: candidate.seq,
            entity: "profile",
            data: {
              id: p.id,
              ownerId: p.ownerId,
              templateId: p.templateId,
              printerName: p.printerName,
              settingsJson: p.settingsJson,
              revision: p.revision,
              changeSeq: p.changeSeq,
              createdAt: p.createdAt,
              updatedAt: p.updatedAt,
            },
          });
          continue;
        }
        if (candidate.entity === "setting") {
          const s = candidate.setting;
          changes.push({
            seq: candidate.seq,
            entity: "setting",
            data: {
              ownerId: s.userId,
              key: s.key,
              value: s.value,
              revision: s.revision,
              changeSeq: s.changeSeq,
              updatedAt: s.updatedAt,
            },
          });
          continue;
        }
        if (candidate.entity === "font") {
          const f = candidate.font;
          changes.push({
            seq: candidate.seq,
            entity: "font",
            data: {
              id: f.id,
              ownerId: f.ownerId,
              name: f.name,
              format: f.format,
              sizeBytes: f.sizeBytes,
              sha256: f.sha256,
              revision: f.revision,
              changeSeq: f.changeSeq,
              createdAt: f.createdAt,
              updatedAt: f.updatedAt,
            },
          });
          continue;
        }
        const headVersionNo = headByTemplate.get(candidate.template.id) ?? 0;
        changes.push({
          seq: candidate.seq,
          entity: "template",
          origin: candidate.origin,
          data: toTemplateView(candidate.template),
          headVersionNo,
        });
      }

      return {
        changes,
        nextCursor: syncNextCursor(
          query.cursor,
          trimmed.map((candidate) => candidate.seq),
          consumedSeqs,
        ),
        hasMore,
      };
    },

    async purgeTombstones(olderThan: Date): Promise<number> {
      const result = await db.tombstone.deleteMany({
        where: { deletedAt: { lte: olderThan } },
      });
      return result.count;
    },
  };
}

function estimateSize(candidate: {
  kind: string;
  template?: PrismaTemplate;
  dataset?: { name: string; dataJson: string };
  profile?: { printerName: string; settingsJson: string };
  setting?: { key: string; value: string };
  font?: { name: string };
}): number {
  if (candidate.kind === "delete") {
    return 100;
  }
  if (candidate.dataset) {
    return (
      Buffer.byteLength(candidate.dataset.dataJson, "utf8") +
      Buffer.byteLength(candidate.dataset.name, "utf8") +
      300
    );
  }
  if (candidate.profile) {
    return (
      Buffer.byteLength(candidate.profile.settingsJson, "utf8") +
      Buffer.byteLength(candidate.profile.printerName, "utf8") +
      300
    );
  }
  if (candidate.setting) {
    return (
      Buffer.byteLength(candidate.setting.value, "utf8") +
      Buffer.byteLength(candidate.setting.key, "utf8") +
      200
    );
  }
  if (candidate.font) {
    return Buffer.byteLength(candidate.font.name, "utf8") + 300;
  }
  const t = candidate.template as PrismaTemplate;
  return (
    Buffer.byteLength(t.body, "utf8") +
    Buffer.byteLength(t.css, "utf8") +
    Buffer.byteLength(t.readme, "utf8") +
    Buffer.byteLength(t.name, "utf8") +
    Buffer.byteLength(t.summary, "utf8") +
    500
  );
}
