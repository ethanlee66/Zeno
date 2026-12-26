/**
 * `next` with every part that equals `prev` replaced by `prev`'s own object, so memoised views of unchanged parts do
 * not render again; `prev` itself when nothing changed. List items are matched by `id` when they have one.
 */
export function reuseUnchanged<T>(prev: unknown, next: T): T {
  if (Object.is(prev, next) || !prev || !next || typeof prev !== "object" || typeof next !== "object" || Array.isArray(prev) !== Array.isArray(next)) return next;
  if (Array.isArray(next)) {
    const before = prev as unknown[];
    const idOf = (v: unknown) => (v as { id?: unknown } | null)?.id;
    const byId = new Map(before.map((v) => [idOf(v), v]));
    const out = next.map((v, i) => reuseUnchanged(idOf(v) === undefined ? before[i] : byId.get(idOf(v)), v));
    return (out.length === before.length && out.every((v, i) => Object.is(v, before[i])) ? prev : out) as T;
  }
  const before = prev as Record<string, unknown>;
  const out: Record<string, unknown> = {};
  let same = Object.keys(before).length === Object.keys(next).length;
  for (const [key, value] of Object.entries(next)) {
    out[key] = reuseUnchanged(before[key], value);
    if (!Object.is(out[key], before[key]) || !(key in before)) same = false;
  }
  return (same ? prev : out) as T;
}

/**
 * Loader of a polled endpoint. It sends the ETag, and unchanged data keeps its identity ({@link reuseUnchanged}).
 *
 * `load()` joins a request that is on its way. `load(true)` is for right after a change: a request sent before the
 * change may carry the old state, so a new one is sent and the older one resolves with the newer answer.
 */
export function polledLoader<T>(url: string, fail: (body: unknown, status: number) => Error): (fresh?: boolean) => Promise<T> {
  let etag: string | null = null, cache: T | null = null, latest: Promise<T> | null = null;
  let sent = 0, applied = 0;

  async function request(id: number): Promise<T> {
    const known = cache;
    const res = await fetch(url, { headers: known && etag ? { "If-None-Match": etag } : {} });
    const body: unknown = res.status === 304 ? known : await res.json().catch(() => null);
    if (id < sent && latest) return latest;
    if (id < applied && cache) return cache;
    if (!body || (!res.ok && res.status !== 304)) throw fail(body, res.status);
    applied = id;
    if (res.status !== 304) { etag = res.headers.get("etag"); cache = reuseUnchanged(cache, body as T); }
    return cache as T;
  }

  return (fresh = false) => {
    if (latest && !fresh) return latest;
    const req = request(++sent);
    latest = req;
    const done = () => { if (latest === req) latest = null; };
    req.then(done, done);
    return req;
  };
}
