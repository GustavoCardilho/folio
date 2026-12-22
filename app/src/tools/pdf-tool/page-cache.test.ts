import { describe, expect, test } from "bun:test";

import { BoundedLruCache, pageRenderKey, RenderQueue } from "./page-cache";

describe("BoundedLruCache", () => {
  test("evicts least recently used entries and invokes eviction callback", () => {
    const evicted: string[] = [];
    const cache = new BoundedLruCache<string>(2, (_k, v) => evicted.push(v));

    cache.set("a", "blob:a");
    cache.set("b", "blob:b");
    expect(cache.get("a")).toBe("blob:a"); // refreshes "a"
    cache.set("c", "blob:c"); // evicts "b"

    expect(cache.has("b")).toBe(false);
    expect(cache.has("a")).toBe(true);
    expect(cache.has("c")).toBe(true);
    expect(evicted).toEqual(["blob:b"]);

    cache.clear();
    expect(evicted).toEqual(["blob:b", "blob:a", "blob:c"]);
    expect(cache.size).toBe(0);
  });
});

describe("RenderQueue", () => {
  test("drops stale queued renders on prune and discards stale in-flight results on reset", async () => {
    const queue = new RenderQueue<string>(1);
    let resolveFirst!: (val: string) => void;
    const started: string[] = [];
    const delivered: string[] = [];
    const discarded: string[] = [];

    queue.enqueue({
      key: "p1",
      run: () => {
        started.push("p1");
        return new Promise<string>((r) => {
          resolveFirst = r;
        });
      },
      onResult: (v) => delivered.push(v),
      onDiscard: (v) => discarded.push(v),
    });

    queue.enqueue({
      key: "p2",
      run: async () => {
        started.push("p2");
        return "img-2";
      },
      onResult: (v) => delivered.push(v),
    });

    queue.enqueue({
      key: "p3",
      run: async () => {
        started.push("p3");
        return "img-3";
      },
      onResult: (v) => delivered.push(v),
    });

    // Duplicate key is ignored.
    expect(
      queue.enqueue({
        key: "p2",
        run: async () => "dup",
        onResult: (v) => delivered.push(v),
      }),
    ).toBe(false);

    // Prune p2 (scrolled out of view) before it starts.
    queue.prune((key) => key !== "p2");

    // Reset generation (zoom changed) while p1 is still in flight.
    queue.reset();
    resolveFirst("img-1");
    await new Promise((r) => setTimeout(r, 10));

    expect(started).toEqual(["p1"]);
    expect(delivered).toEqual([]);
    expect(discarded).toEqual(["img-1"]);
  });

  test("quantizes render scale into stable cache keys", () => {
    expect(pageRenderKey("doc1", 3, 1.5001)).toBe("doc1:3:150");
    expect(pageRenderKey("doc1", 3, 1.4999)).toBe("doc1:3:150");
  });
});
