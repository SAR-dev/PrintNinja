import { existsSync } from "node:fs";
import path from "node:path";
import fastifyStatic from "@fastify/static";
import type { FastifyInstance } from "fastify";
import { NotFoundError } from "../../domain/errors.js";

/**
 * The Markdown guides, built by `pnpm --filter server docs:build` into
 * `public/docs`. Vercel serves that directory directly; locally this plugin
 * does the same. The OpenAPI UI lives at /api-docs so it cannot shadow /docs.
 *
 * A build made with SKIP_DOCS_BUILD=1 has no output directory, so requests
 * answer 404 instead of failing to register the static plugin.
 */
export async function docsRoutes(app: FastifyInstance): Promise<void> {
  const root = path.join(process.cwd(), "public", "docs");
  if (!existsSync(root)) {
    const missing = async () => {
      throw new NotFoundError("Documentation not built");
    };
    app.get("/docs", { schema: { hide: true } }, missing);
    app.get("/docs/*", { schema: { hide: true } }, missing);
    return;
  }

  await app.register(fastifyStatic, {
    root,
    prefix: "/docs/",
    decorateReply: false,
  });

  app.get("/docs", { schema: { hide: true } }, async (_request, reply) =>
    reply.redirect("/docs/"),
  );
}
