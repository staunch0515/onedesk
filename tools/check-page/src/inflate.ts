/**
 * Decompression with the browser's own `DecompressionStream` (also in Node 22): `deflate` is zlib (PDF's
 * `/FlateDecode`), `deflate-raw` is bare deflate (zip method 8). Stops with an error past `limit` bytes.
 */

async function run(format: "deflate" | "deflate-raw", data: Uint8Array, limit: number): Promise<Uint8Array> {
  const ds = new DecompressionStream(format);
  const writer = ds.writable.getWriter();
  const writing = writer.write(data as Uint8Array<ArrayBuffer>).then(() => writer.close());
  writing.catch(() => {});
  const reader = ds.readable.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.length;
    if (total > limit) {
      await reader.cancel().catch(() => {});
      throw new Error("too big");
    }
    chunks.push(value);
  }
  await writing;
  const out = new Uint8Array(total);
  let at = 0;
  for (const c of chunks) {
    out.set(c, at);
    at += c.length;
  }
  return out;
}

/** zlib (`/FlateDecode`). */
export function inflateZlib(data: Uint8Array, limit: number): Promise<Uint8Array> {
  return run("deflate", data, limit);
}

/** Bare deflate (zip). */
export function inflateRaw(data: Uint8Array, limit: number): Promise<Uint8Array> {
  return run("deflate-raw", data, limit);
}
