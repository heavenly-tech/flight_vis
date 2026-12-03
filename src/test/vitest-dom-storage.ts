/**
 * Node 22+ can expose an experimental global `localStorage` without working
 * Storage methods, which shadows jsdom during vitest runs. Replace with a
 * minimal in-memory Storage when that happens (no jsdom import — types live in lib).
 */

class MemoryStorage implements Storage {
  private readonly map = new Map<string, string>();

  get length(): number {
    return this.map.size;
  }

  clear(): void {
    this.map.clear();
  }

  getItem(key: string): string | null {
    return this.map.has(key) ? (this.map.get(key) as string) : null;
  }

  key(index: number): string | null {
    return [...this.map.keys()][index] ?? null;
  }

  removeItem(key: string): void {
    this.map.delete(key);
  }

  setItem(key: string, value: string): void {
    this.map.set(key, String(value));
  }
}

function storageBroken(): boolean {
  const ls = globalThis.localStorage as Storage | undefined;
  return (
    typeof ls !== "undefined" &&
    (ls === null || typeof ls.getItem !== "function")
  );
}

if (storageBroken()) {
  const storage = new MemoryStorage();
  Object.defineProperty(globalThis, "localStorage", {
    value: storage,
    configurable: true,
    writable: true,
  });
  Object.defineProperty(globalThis, "sessionStorage", {
    value: new MemoryStorage(),
    configurable: true,
    writable: true,
  });
}