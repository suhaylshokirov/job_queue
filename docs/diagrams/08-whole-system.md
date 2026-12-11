# Diagram 8: The whole system

Every piece of the project on one page, and which ones talk to which. Start here when drawing the
architecture; the other diagrams zoom into one box each.

## The picture

```
 YOU / PRODUCER                                                    (make seed, nc, scripts/try.sh)
 ─────────────
  "add parse_dates"  ─┐
  "add split_genres" ─┤  TCP, port 4747, one line per command and per reply (D32, D33)
                      │
                      ▼
 ┌────────────────────────────── Rust server  (job_queue, std only, one thread, D15) ──────────────────┐
 │                                                                                                      │
 │   main.rs ── reads a line ─▶ protocol.rs ── Command ─▶ queue.rs (waiting / taken / dead, 7 s limit) │
 │      │                                                      │                                        │
 │      │◀────────────── what changed ─────────────────────────┘                                        │
 │      │                                                                                               │
 │      ├─▶ storage.rs ─▶ logs/queue/{waiting,taken,done,dead}/job_<id>.log   (survives kill -9, D47)    │
 │      ├─▶ monitor.rs ─▶ the server's terminal: TAKE / DONE / RETRY / DEAD with counts (D54)           │
 │      └─▶ protocol.rs ─▶ the reply line                                                               │
 └──────────────────────────────────────────────────────────────────────────────────────────────────────┘
                      ▲
                      │  TCP: "take" → "job 3 parse_dates" … "confirm 3" → "confirmed!"
                      │
 ┌────────────────────┴───────────────── Python worker  (worker/, D59, D66) ───────────────────────────┐
 │                                                                                                      │
 │   worker.py (the loop) ──▶ client.py (protocol text)                                                 │
 │        │                                                                                             │
 │        └─ run_task(conn, name) ─▶ tasks.py ──▶ clean.py (pandas: a column in, a column out)          │
 │                                      │                                                               │
 └──────────────────────────────────────┼───────────────────────────────────────────────────────────────┘
                                        │  psycopg, one transaction per task (D62)
                                        ▼
 ┌──────────────────────────── PostgreSQL, database `netflix` ─────────────────────────────────────────┐
 │                                                                                                      │
 │   raw_titles  ◀── read-only for every task (D61)         titles          ◀── each task fills ITS     │
 │   (CSV as text)                                          title_genres        OWN columns only        │
 │        ▲                                                                                             │
 └────────┼─────────────────────────────────────────────────────────────────────────────────────────────┘
          │  make db-load (setup, not a job, D63)
   data/netflix_titles.csv   (50 dirty rows, written by hand)
```

## Who talks to whom

| From | To | How | What is said |
|---|---|---|---|
| producer (`enqueue.py`, `nc`) | server | TCP lines | `add <task name>` → `ok <id>` |
| worker (`client.py`) | server | TCP lines | `take` → `job <id> <name>` or `empty`; `confirm <id>` → `confirmed!` or `error, reason: …` |
| worker (`tasks.py`) | Postgres | psycopg, SQL | read `raw_titles`; upsert into `titles` / `title_genres`, one transaction per task |
| `load_raw.py` | Postgres | `COPY` | the CSV into `raw_titles` (once, by hand) |
| server (`storage.rs`) | disk | files | one `job_<id>.log` per job, moved between four folders |
| server (`monitor.rs`) | your terminal | text | one line per change |

The server and the worker **never share anything but the TCP connection**: the server knows
nothing about Postgres or about what a payload means, and the worker knows nothing about the job
files. The payload is the only thing that crosses (a task name, D66).

## A job's whole life, across all the pieces

```
 1 add            producer ─▶ server        job_7 is written to logs/queue/waiting/   reply "ok 7"
 2 take           worker   ─▶ server        job_7 moves to taken/, 7 s clock starts   reply "job 7 parse_dates"
 3 run            worker   ─▶ Postgres      read raw, clean with pandas, upsert, COMMIT
 4 confirm        worker   ─▶ server        job_7 moves to done/                      reply "confirmed!"

 if step 3 fails:  no step 4 → 7 s pass → the next command moves job_7 back to waiting/ (RETRY) → step 2 again
                   → after the 3rd take it moves to dead/ (DEAD) and nobody takes it again
 if the server is killed at any moment: restart reads the four folders back (diagram 5); taken jobs
                   get a fresh 7 s (D20)
```

## Where each guarantee comes from

| Guarantee | Comes from |
|---|---|
| A job isn't lost when the server crashes | `storage.rs` saves (and syncs) before replying (D14, D22) |
| A job whose worker died is not lost | the 7 s limit puts it back (D4); `confirm` is the only way out of `taken/` |
| A job that always fails doesn't loop forever | set aside after 3 takes (D5) |
| A job that runs twice does no harm | every task can be repeated and has its own columns (D58, D61) |
| A half-finished task leaves no mess | one transaction per task (D62) |
| The result doesn't depend on job order | `raw_titles` never changes, no two tasks share a column (D61) |

## What is not there yet

- **One queue only; one client at a time.** The server is single-threaded, so a second worker waits
  for the first one's connection to close. Both are the "later" items in `docs/todo.md`.
- **A client that connects and says nothing blocks everyone** (no read timeout, D34). It's the price of
  one connection at a time, and it goes away with threads.
- **`done/` only grows.** Every finished job's file is kept; nothing cleans it up yet.
