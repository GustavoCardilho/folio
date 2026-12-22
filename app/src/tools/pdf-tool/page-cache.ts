/**
 * Bounded LRU cache for Blob object URLs and a concurrency-limited render
 * queue that drops stale jobs when scrolling or zooming fast.
 */

export class BoundedLruCache<V> {
  private readonly entries = new Map<string, V>();
  private readonly maxSize: number;
  private readonly onEvict?: (key: string, value: V) => void;

  constructor(maxSize: number, onEvict?: (key: string, value: V) => void) {
    this.maxSize = Math.max(1, maxSize);
    this.onEvict = onEvict;
  }

  get size(): number {
    return this.entries.size;
  }

  has(key: string): boolean {
    return this.entries.has(key);
  }

  get(key: string): V | undefined {
    const value = this.entries.get(key);
    if (value === undefined) return undefined;
    // Refresh recency.
    this.entries.delete(key);
    this.entries.set(key, value);
    return value;
  }

  set(key: string, value: V): void {
    const existing = this.entries.get(key);
    if (existing !== undefined) {
      this.entries.delete(key);
      if (existing !== value) this.onEvict?.(key, existing);
    }
    this.entries.set(key, value);
    while (this.entries.size > this.maxSize) {
      const oldestKey = this.entries.keys().next().value;
      if (oldestKey === undefined) break;
      const oldestValue = this.entries.get(oldestKey);
      this.entries.delete(oldestKey);
      if (oldestValue !== undefined) this.onEvict?.(oldestKey, oldestValue);
    }
  }

  delete(key: string): boolean {
    const existing = this.entries.get(key);
    if (existing === undefined) return false;
    this.entries.delete(key);
    this.onEvict?.(key, existing);
    return true;
  }

  clear(): void {
    if (this.onEvict) {
      for (const [key, value] of this.entries) {
        this.onEvict(key, value);
      }
    }
    this.entries.clear();
  }
}

export interface QueuedRenderTask<T> {
  key: string;
  generation: number;
  run: () => Promise<T>;
  onResult: (value: T) => void;
  onDiscard?: (value: T) => void;
  onError?: (err: unknown) => void;
}

/**
 * Concurrency-limited render queue.
 * - Deduplicates pending/in-flight requests by `key`.
 * - Bumping `generation` drops all queued stale work immediately and discards
 *   stale in-flight results via `onDiscard` (so Blob URLs are never leaked).
 * - `prune(keepKey)` drops queued jobs that scrolled out of view before they start.
 */
export class RenderQueue<T> {
  private readonly concurrency: number;
  private generation = 0;
  private active = 0;
  private readonly pending: QueuedRenderTask<T>[] = [];
  private readonly keys = new Set<string>();

  constructor(concurrency = 2) {
    this.concurrency = Math.max(1, concurrency);
  }

  currentGeneration(): number {
    return this.generation;
  }

  /** Invalidate all queued and in-flight renders (e.g. zoom or document change). */
  reset(): number {
    this.generation += 1;
    for (const task of this.pending) {
      this.keys.delete(task.key);
    }
    this.pending.length = 0;
    return this.generation;
  }

  /** Drop queued (not yet started) tasks that are no longer visible. */
  prune(keepKey: (key: string) => boolean): void {
    let write = 0;
    for (let i = 0; i < this.pending.length; i += 1) {
      const task = this.pending[i];
      if (keepKey(task.key)) {
        this.pending[write] = task;
        write += 1;
      } else {
        this.keys.delete(task.key);
      }
    }
    this.pending.length = write;
  }

  enqueue(task: Omit<QueuedRenderTask<T>, "generation">): boolean {
    if (this.keys.has(task.key)) return false;
    this.keys.add(task.key);
    this.pending.push({ ...task, generation: this.generation });
    this.pump();
    return true;
  }

  private pump(): void {
    while (this.active < this.concurrency && this.pending.length > 0) {
      const task = this.pending.shift();
      if (!task) break;
      if (task.generation !== this.generation) {
        this.keys.delete(task.key);
        continue;
      }
      this.active += 1;
      task
        .run()
        .then((value) => {
          if (task.generation === this.generation) {
            task.onResult(value);
          } else {
            task.onDiscard?.(value);
          }
        })
        .catch((err) => {
          if (task.generation === this.generation) {
            task.onError?.(err);
          }
        })
        .finally(() => {
          this.active -= 1;
          this.keys.delete(task.key);
          this.pump();
        });
    }
  }
}

/** Build a stable cache key for a rendered page at a rounded pixel scale. */
export function pageRenderKey(docId: string, page: number, renderScale: number): string {
  const quantized = Math.round(renderScale * 100);
  return `${docId}:${page}:${quantized}`;
}
