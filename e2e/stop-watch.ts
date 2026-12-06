/**
 * Diagnostics for "worker-0 process did not exit within 300000ms after stop" (todo.md): Playwright force-kills a test
 * worker that sends no heartbeat for 5 minutes after it was told to stop. Loaded with the config, so it runs in every
 * test worker. From the stop on it records what still holds the worker (`getActiveResourcesInfo`) every 20 s; a
 * thread of its own notices when the worker's main thread stops answering (a synchronous call that never returns) and
 * records the worker's child processes then (what a `spawnSync`/`execFileSync` may be waiting on). Everything goes to
 * `test-results/worker-stop-<pid>.log` and, after a minute, to stderr. Nothing is written when the worker exits in time.
 */
import { appendFileSync, mkdirSync } from "node:fs";
import path from "node:path";
import { Worker } from "node:worker_threads";

const STEP_MS = 20_000;
const LOUD_AFTER_MS = 60_000;

if (process.env.TEST_WORKER_INDEX !== undefined) {
  process.on("message", (m: unknown) => {
    if ((m as { method?: string } | null)?.method !== "__stop__") return;
    const dir = path.resolve(import.meta.dirname, "..", "test-results");
    const file = path.join(dir, `worker-stop-${process.pid}.log`);
    const t0 = Date.now();
    let loud = false;
    const note = (s: string) => {
      const line = `[stop-watch ${process.pid} +${Math.round((Date.now() - t0) / 1000)}s] ${s}\n`;
      try {
        mkdirSync(dir, { recursive: true });
        appendFileSync(file, line);
      } catch {
        /* diagnostics only */
      }
      if (loud) process.stderr.write(line);
    };
    const shared = new Int32Array(new SharedArrayBuffer(4));
    const tick = setInterval(() => {
      Atomics.store(shared, 0, Math.round((Date.now() - t0) / 1000));
      if (Date.now() - t0 < LOUD_AFTER_MS - STEP_MS) return;
      loud = Date.now() - t0 >= LOUD_AFTER_MS;
      note(`still running; open: ${JSON.stringify(process.getActiveResourcesInfo())}`);
    }, STEP_MS);
    tick.unref();
    // The main thread's heartbeat is `shared[0]`; when it stays put the thread is blocked: name the children.
    const watcher = new Worker(
      `const { workerData } = require("node:worker_threads");
       const { execFileSync } = require("node:child_process");
       const { appendFileSync } = require("node:fs");
       const shared = new Int32Array(workerData.buf);
       let last = -1, still = 0;
       setInterval(() => {
         const now = Atomics.load(shared, 0);
         if (now !== last) { last = now; still = 0; return; }
         if (++still !== 3) return;
         let ps = "";
         try { ps = execFileSync("/bin/ps", ["-axo", "pid,ppid,etime,command"], { encoding: "utf8", timeout: 5000 }); } catch (e) { ps = String(e); }
         const mine = ps.split("\\n").filter((l) => l.trim().split(/\\s+/)[1] === String(workerData.pid));
         const line = "[stop-watch " + workerData.pid + "] the main thread is blocked; its child processes:\\n" + mine.join("\\n") + "\\n";
         try { appendFileSync(workerData.file, line); } catch {}
         process.stderr.write(line);
       }, ${STEP_MS});`,
      { eval: true, workerData: { buf: shared.buffer, pid: process.pid, file } },
    );
    watcher.unref();
  });
}
