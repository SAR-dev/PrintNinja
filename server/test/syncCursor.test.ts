import { describe, expect, it } from "vitest";
import { syncNextCursor } from "../src/infra/db/sync.js";

describe("syncNextCursor", () => {
  it("uses the last emitted change when a page emits anything", () => {
    expect(syncNextCursor(1n, [7n, 9n], [7n, 9n, 11n])).toBe(9n);
  });

  it("advances past rows that were filtered out", () => {
    expect(syncNextCursor(4n, [], [4n, 6n, 8n])).toBe(6n);
  });

  it("keeps the cursor when nothing new was consumed", () => {
    expect(syncNextCursor(4n, [], [1n, 2n, 4n])).toBe(4n);
  });
});
