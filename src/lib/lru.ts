// Byte-capped LRU for Shelf icons/thumbnails (data URLs). Module-level
// so tiles paint instantly on panel remount instead of flashing blank.
export class ByteLru<V> {
  private map = new Map<string, { v: V; bytes: number }>();
  private total = 0;
  constructor(private cap: number) {}

  get(key: string): V | undefined {
    const e = this.map.get(key);
    if (!e) return undefined;
    // Refresh recency.
    this.map.delete(key);
    this.map.set(key, e);
    return e.v;
  }

  set(key: string, v: V, bytes: number) {
    const old = this.map.get(key);
    if (old) {
      this.total -= old.bytes;
      this.map.delete(key);
    }
    if (bytes > this.cap) return; // one huge entry never evicts everything
    this.map.set(key, { v, bytes });
    this.total += bytes;
    while (this.total > this.cap) {
      const first = this.map.keys().next().value as string;
      const e = this.map.get(first)!;
      this.map.delete(first);
      this.total -= e.bytes;
    }
  }

  get size() {
    return this.map.size;
  }
  get bytes() {
    return this.total;
  }
}
