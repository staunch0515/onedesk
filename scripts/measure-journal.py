#!/usr/bin/env python3
"""Stage 5 §19 step 1 (§0.2): how big the journal stays once it is cleaned, thinned and sent in compressed segments.

Reads a workspace database made by `crates/kernel/tests/baseline.rs` (one person's year) and works out, without
changing it:

- the whole journal (what stage 4 measured: nothing ever cleaned);
- a snapshot of all synced content (what "opening the books" writes into the sync box, deflated);
- what one day of entries weighs, sent as segments (one per sync round, deflated as a whole) with and without thinning;
- the steady state: in the box, two snapshots plus the entries since the newer one (a snapshot is written after 500
  entries or 2 MB); on this computer, the entries no other copy has seen yet (here: three days, a computer that is
  off over a weekend).

The baseline spreads its 40,000 changes evenly over 265 working days (150 a day, 8 hours a day), so a sync round
(every 30 s) rarely holds two saves of the same page: thinning shows little here. Real typing saves in bursts.

Usage: python3 scripts/measure-journal.py <workspace.db>
"""
import json
import sqlite3
import sys
import zlib
from collections import defaultdict

DAYS = 265
ROUND_S = 30
HOURS = 8


def unpack(data, packed):
    return zlib.decompress(data, -15).decode() if packed else bytes(data).decode()


def deflate(text):
    c = zlib.compressobj(6, zlib.DEFLATED, -15)
    return len(c.compress(text.encode()) + c.flush())


def main(path):
    db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    rows = db.execute("SELECT unit, writer, seq, ts, op, data, packed, length(data) FROM journal ORDER BY ts").fetchall()
    n = len(rows)
    stored = sum(r[7] for r in rows)
    entries = []
    for unit, writer, seq, ts, op, data, packed, _ in rows:
        try:
            entries.append(json.loads(unpack(data, packed)))
        except Exception:
            entries.append({"op": op, "ts": ts})
    plain = sum(len(json.dumps(e, ensure_ascii=False, separators=(",", ":")).encode()) for e in entries)
    tables = {}
    for t in ["journal", "aux_log", "journal_seen"]:
        try:
            tables[t] = db.execute(f"SELECT sum(pgsize) FROM dbstat WHERE name = ?", (t,)).fetchone()[0]
        except Exception:
            tables[t] = None

    # A snapshot: every synced resource row's content (registers), deflated.
    res = db.execute(
        "SELECT id, kind, plugin_version, tree, parent_id, ord, name, description, tags, body, default_env, unit_root "
        "FROM resources WHERE external_key IS NULL AND tree IS NOT 'core:plugin-state' AND origin <> 'copy'"
    ).fetchall()
    snap_text = "\n".join(json.dumps(list(r), ensure_ascii=False, separators=(",", ":")) for r in res)
    heads = db.execute("SELECT count(*) FROM field_heads").fetchone()[0]
    snapshot = deflate(snap_text)

    # Simulated time: entry i happens on day i*DAYS/n, spread over HOURS of that day; rounds every ROUND_S seconds.
    per_round = defaultdict(list)
    for i, e in enumerate(entries):
        day = i * DAYS // n
        within = (i - day * n / DAYS) / (n / DAYS)
        sec = day * 86400 + within * HOURS * 3600
        per_round[int(sec // ROUND_S)].append(e)

    def segment_bytes(thin):
        total = 0
        thinned = 0
        for es in per_round.values():
            chains = defaultdict(list)
            for e in es:
                chains[(e.get("unit"), e.get("w"))].append(e)
            for chain in chains.values():
                if thin:
                    replaced = defaultdict(set)
                    out = []
                    for e in reversed(chain):
                        e = json.loads(json.dumps(e))
                        if e.get("op") == "set":
                            for k, w in (e.get("fields") or {}).items():
                                if e.get("ts") in replaced[(e.get("id"), k)] and "v" in w:
                                    del w["v"]
                                    w["h"] = "0" * 64
                                    thinned += 1
                                replaced[(e.get("id"), k)].update(w.get("r") or [])
                        out.append(e)
                    chain = list(reversed(out))
                total += deflate("\n".join(json.dumps(e, ensure_ascii=False, separators=(",", ":")) for e in chain)) + 200
        return total, thinned

    seg_plain, _ = segment_bytes(False)
    seg_thin, thinned = segment_bytes(True)
    per_day = seg_thin / DAYS
    # Box steady state: two snapshots, plus up to 500 entries / 2 MB since the newer one.
    since = min(500 * seg_thin / n, 2 * 1024 * 1024)
    box = 2 * snapshot + since
    local = 3 * per_day
    mb = lambda b: round(b / 1048576, 1) if b is not None else None
    out = {
        "entries": n,
        "journal stored (deflated over 1 KB), MB": mb(stored),
        "journal plain JSON, MB": mb(plain),
        "journal tables in the database, MB": {k: mb(v) for k, v in tables.items()},
        "resources in a snapshot": len(res),
        "field_heads rows": heads,
        "snapshot (deflated), MB": mb(snapshot),
        "sync rounds with entries": len(per_round),
        "a year sent as segments, MB": mb(seg_plain),
        "a year sent as thinned segments, MB": mb(seg_thin),
        "values left out by thinning": thinned,
        "one day sent, MB": mb(per_day),
        "box steady state (2 snapshots + since the newer), MB": mb(box),
        "this computer's journal steady state (3 days unseen), MB": mb(local),
    }
    print(json.dumps(out, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main(sys.argv[1])
