import path from "node:path";
import fastifyStatic from "@fastify/static";
import type { FastifyInstance } from "fastify";

/**
 * The Markdown guides, built by `pnpm --filter server docs:build` into
 * `public/docs`. Vercel serves that directory directly; locally this plugin
 * does the same. The OpenAPI UI lives at /api-docs so it cannot shadow /docs.
 */
export async function docsRoutes(app: FastifyInstance): Promise<void> {
  const root = path.join(process.cwd(), "public", "docs");
  await app.register(fastifyStatic, {
    root,
    prefix: "/docs/",
    decorateReply: false,
  });

  app.get("/docs", { schema: { hide: true } }, async (_request, reply) =>
    reply.redirect("/docs/"),
  );
}
