/** 有界的展示缓存与请求调度；不授权任何文件操作。 */
export function iconRequestKey(id: string, version: string | undefined, size: number): string {
  return JSON.stringify([id, version ?? "", size]);
}

export function acceptsIconResult(
  currentVersion: string | undefined, expectedVersion: string | undefined,
  wantedKey: string | undefined, resultKey: string, itemExists: boolean,
): boolean {
  return itemExists && currentVersion === expectedVersion && wantedKey === resultKey;
}

export class IconCache {
  private cache = new Map<string, string>();
  private pending = new Map<string, Promise<string>>();
  private failures = new Map<string, number>();
  private queue: (() => Promise<void>)[] = [];
  private bytes = 0;
  private running = 0;

  constructor(
    private extract: (id: string, size: number) => Promise<string>,
    private evicted: (key: string) => void = () => {},
    private maxEntries = 128,
    private maxBytes = 16 * 1024 * 1024,
    private concurrency = 3,
    private maxPending = 128,
  ) {}

  request(id: string, version: string | undefined, size: number): Promise<string> {
    const key = iconRequestKey(id, version, size);
    const hit = this.cache.get(key);
    if (hit !== undefined) {
      this.cache.delete(key); this.cache.set(key, hit);
      return Promise.resolve(hit);
    }
    const existing = this.pending.get(key);
    if (existing) return existing;
    if ((this.failures.get(key) ?? 0) > Date.now()) return Promise.reject(new Error("icon retry cooling down"));
    if (this.pending.size >= this.maxPending) return Promise.reject(new Error("icon queue full"));
    let start!: () => Promise<void>;
    const result = new Promise<string>((resolve, reject) => {
      start = async () => {
        try {
          const data = await this.extract(id, size);
          if (!data) throw new Error("empty icon image");
          // JS 字符串按 UTF-16 估算；超大单项不进入缓存或展示引用。
          if (data.length * 2 > this.maxBytes) throw new Error("icon exceeds cache budget");
          this.cache.set(key, data); this.bytes += data.length * 2;
          while (this.cache.size > this.maxEntries || this.bytes > this.maxBytes) {
            const oldest = this.cache.keys().next().value!;
            this.bytes -= this.cache.get(oldest)!.length * 2;
            this.cache.delete(oldest); this.evicted(oldest);
          }
          this.failures.delete(key); resolve(data);
        } catch (error) {
          this.failures.set(key, Date.now() + 1200);
          while (this.failures.size > this.maxEntries) this.failures.delete(this.failures.keys().next().value!);
          reject(error);
        } finally { this.pending.delete(key); }
      };
    });
    this.pending.set(key, result); this.queue.push(start); this.pump();
    return result;
  }

  private pump() {
    while (this.running < this.concurrency && this.queue.length) {
      const next = this.queue.shift()!; this.running += 1;
      void next().finally(() => { this.running -= 1; this.pump(); });
    }
  }

  invalidate(id: string) {
    for (const key of this.cache.keys()) {
      if (JSON.parse(key)[0] !== id) continue;
      this.bytes -= this.cache.get(key)!.length * 2;
      this.cache.delete(key);
    }
    for (const key of this.failures.keys()) if (JSON.parse(key)[0] === id) this.failures.delete(key);
  }
}
