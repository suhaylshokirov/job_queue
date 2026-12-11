# The worker loop over TCP — design

Date: 2026-12-11. Status: approved by the user 2026-12-11 (failure handling); the other calls
below are Claude's, marked as such. Decisions: D66 to D70.

## Why

Part 7 built the cleaning tasks, but a human has to start each one with `make task`. This part is the
missing link: a Python program that connects to the Rust server, takes a job, runs the task named in
the payload, and confirms it. With it the whole demo runs by itself: `add normalize_countries` in one
terminal, and in another you watch the server move the job and the clean table fill up.

The Rust server doesn't change. The worker is just another client of the three commands (D33).

## Goals

- `python worker/worker.py` connects to `127.0.0.1:4747` and works until stopped.
- Per job: `take` → `run_task(conn, payload)` → `confirm <id>`.
- A job whose task fails is **not confirmed**. The server's time limit (7 s, D26) puts it back in the
  line and, after 3 takes, in `dead/` (D5). The worker has no retry code of its own.
- One line per event on the worker's terminal, so the mentors can follow it next to the server's.
- A way to put the 7 jobs in the queue (`make seed`), and a way to run the worker until the queue is
  empty (`make worker-drain`).
- Tests that don't need the Rust server (a fake server in a thread) and one end-to-end check with the
  real server.

## Non-goals

- Several workers at once, or threads. The server still handles one client at a time (D15), so two
  workers would wait for each other. That is the "threads" extra, later.
- Keeping the task running past the 7 s limit (no heartbeat/extend command exists).
- Reconnecting. If the server goes away the worker stops (D70).

## Anti-goals

- The worker confirming a job whose task failed (that would lose the job for good).
- The worker crashing because of one bad job (an unknown task name must not stop the loop).
- Protocol text spread around the loop code: only `client.py` knows the words `take`, `job`, `empty` (D69).

## Approaches

- **1. Two files: `client.py` speaks the protocol, `worker.py` is the loop** ← chosen. Mirrors the
  server's split (D12): text in one place, decisions in another. The loop is tested with a fake
  client, the client with a fake server.
- 2. One script with sockets and the loop together. Shorter, but the loop can't be tested without a
  server, and the protocol text ends up inside the decision code.
- 3. Use `nc` from a shell script and parse its output. No Python state, but no database access and
  no way to catch a task failure. Rejected.

## Design

### `worker/client.py` — `QueueClient`

`QueueClient(host, port)` opens a TCP connection and keeps a text reader on it. Methods:

| Method | Sends | Returns |
|---|---|---|
| `add(payload)` | `add <payload>` | the new ID (int) |
| `take()` | `take` | `(id, payload)` or `None` for `empty` |
| `confirm(id)` | `confirm <id>` | `None` when `confirmed!`; raises `Rejected(reason)` on `error, reason: …` |
| `close()` | nothing | closes the socket |

A reply that doesn't fit (no line at all because the server closed the connection, or a word we
don't know) raises `ProtocolError`. `Rejected` is a normal answer (a late confirm, D60); `ProtocolError`
and `OSError` mean the connection is no good (D70).

### `worker/worker.py` — the loop

```
connect to the server and to Postgres
loop:
    reply = client.take()
    if empty: wait 1 second (once the line is empty, print "idle" once); or stop if --drain
    else:     run run_task(conn, payload)
                 task raised  → print FAILED, do NOT confirm, go on
                 task worked  → client.confirm(id)
                                   Rejected → print LATE (too slow, the job is back in the line)
                                   ok       → print DONE
```

`work_once(client, conn)` does one `take` and returns what happened (`"idle"`, `"done"`, `"failed"`,
`"late"`), so the tests don't need a real clock or an endless loop. `run(...)` calls it forever, or
until the line is empty with `--drain`.

Output, in the style of the server's lines (D54):
`12:04:06  TAKE    job 3  normalize_countries`, then `DONE    job 3  50 rows  0.04s`,
`FAILED  job 4  unknown task: foo  (not confirmed: the server will retry)`,
`LATE    job 5  confirm rejected: that job is expired and is waiting`, `IDLE    nothing waiting`.

### Running it

`make seed` adds the 7 task names. `make worker` runs the loop. `make worker-drain` stops when the
line is empty. `python worker/enqueue.py <payload>…` adds any payloads (used to add a bad one on purpose).

## Claude's calls (not asked)

- Wait 1 second when empty, and `--drain` to exit instead (the user answered "your suggestion" to the
  failure question only).
- `QueueClient` is a class with a socket and a line reader; the worker passes it in, so tests can pass a fake.
- Only the failure handling was approved by the user; everything else here is a proposal they can change.
