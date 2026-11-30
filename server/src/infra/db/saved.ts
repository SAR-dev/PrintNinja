import type {
  ManifestSource,
  PageQuery,
  SavedRepository,
} from "../../domain/templatePorts.js";
import { toPage } from "../../domain/pagination.js";
import type { DbClient } from "./client.js";
import { toTemplateSummaryView, toTemplateView } from "./views.js";
import { bumpSeq } from "./templates.js";

/**
 * Saved rows survive template deletes (no FK to templates — E14 needs
 * the manifest to report them as deleted), so joins are manual and
 * bounded by the 1,000-row per-user quota.
 */
export function createSavedRepository(db: DbClient): SavedRepository {
  return {
    async list(userId: string, query: PageQuery) {
      const saved = await db.savedTemplate.findMany({
        where: { userId },
        orderBy: [{ addedAt: "desc" }, { templateId: "asc" }],
      });
      const templates = await db.template.findMany({
        where: {
          id: { in: saved.map((row) => row.templateId) },
          publishedAt: { not: null },
        },
        include: {
          owner: { select: { handle: true } },
          _count: { select: { versions: true } },
        },
      });
      const byId = new Map(templates.map((t) => [t.id, t]));
      // Unpublished templates are filtered out but their rows
      // survive, so republishing restores the list as it was.
      const items = saved.flatMap((row) => {
        const template = byId.get(row.templateId);
        return template ? [toTemplateSummaryView(template)] : [];
      });
      return toPage(
        items.slice(
          (query.page - 1) * query.pageSize,
          query.page * query.pageSize,
        ),
        items.length,
        query,
      );
    },

    async countByUser(userId: string): Promise<number> {
      return db.savedTemplate.count({ where: { userId } });
    },

    async save(userId: string, templateId: string): Promise<void> {
      await db.$transaction(async (tx) => {
        const seq = await bumpSeq(tx, userId);
        await tx.savedTemplate.upsert({
          where: { userId_templateId: { userId, templateId } },
          // A repeat save re-stamps: the mirror is re-emitted, and the
          // apply is idempotent, so this stays a 204 with no downside.
          update: { changeSeq: seq },
          create: { userId, templateId, changeSeq: seq },
        });
      });
    },

    async unsave(userId: string, templateId: string): Promise<void> {
      await db.$transaction(async (tx) => {
        const deleted = await tx.savedTemplate.deleteMany({
          where: { userId, templateId },
        });
        if (deleted.count === 0) {
          return;
        }
        // The local mirror must go too, on every PC: the tombstone lands
        // in the saver's stream and the pull forgets the row. No tombstone
        // for the author's own row — their own feed owns that lifecycle,
        // and a tombstone here would delete their template locally.
        const template = await tx.template.findUnique({
          where: { id: templateId },
          select: { ownerId: true },
        });
        // A deleted/unpublished template has no row here, but the
        // mirror on other PCs still needs a tombstone — otherwise it
        // survives forever. Only the saver's *own* template is exempt.
        if (template?.ownerId === userId) {
          return;
        }
        const seq = await bumpSeq(tx, userId);
        await tx.tombstone.create({
          data: { userId, seq, entity: "template", entityKey: templateId },
        });
      });
    },

    async listManifest(userId: string): Promise<ManifestSource[]> {
      const saved = await db.savedTemplate.findMany({
        where: { userId },
        orderBy: [{ addedAt: "desc" }, { templateId: "asc" }],
      });
      const templates = await db.template.findMany({
        where: { id: { in: saved.map((row) => row.templateId) } },
        include: {
          owner: { select: { handle: true } },
          _count: { select: { versions: true } },
        },
      });
      const byId = new Map(templates.map((t) => [t.id, t]));
      const out: ManifestSource[] = [];
      for (const row of saved) {
        const template = byId.get(row.templateId) ?? null;
        if (template) {
          out.push({
            templateId: row.templateId,
            addedAt: row.addedAt,
            template: toTemplateView(template),
            deletedAt: null,
          });
          continue;
        }
        const tomb = await db.tombstone.findFirst({
          where: { userId, entity: "template", entityKey: row.templateId },
        });
        out.push({
          templateId: row.templateId,
          addedAt: row.addedAt,
          template: null,
          deletedAt: tomb?.deletedAt ?? null,
        });
      }
      return out;
    },
  };
}
