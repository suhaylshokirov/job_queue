# Diagram 7: The worker loop

The worker (`worker/worker.py`, D66) is a client of the Rust server. It only speaks the three commands
of [diagram 4](04-one-command.md), and it never touches the server's files. This diagram follows
**one job** through the worker, and shows the three ways it can end.

## One job, start to finish (the good case)

```
 worker.py                client.py                 server (Rust)              Postgres
 ─────────                ─────────                 ─────────────              ────────
 work_once()
    │  take()                │
    ├───────────────────────▶│  "take"
    │                        ├──────────────────────▶ expire old jobs, pick the
    │                        │                        oldest waiting job, move it to
    │                        │                        taken/, start its 7 s clock
    │                        │  "job 3 parse_dates"
    │  (3, "parse_dates")    │◀──────────────────────┤
    │◀───────────────────────┤
    │
    │  run_task(conn, "parse_dates")      ← tasks.py (diagram 6)
    ├──────────────────────────────────────────────────────────────────────────▶ read raw_titles,
    │                                                                            clean, upsert
    │◀──────────────────────────────────────────────────────────────────────────  titles.date_added,
    │  50 rows                                                                    COMMIT
    │
    │  confirm(3)            │  "confirm 3"
    ├───────────────────────▶├──────────────────────▶ job 3 → done/
    │                        │  "confirmed!"
    │  (returns)             │◀──────────────────────┤
    │◀───────────────────────┤
    │
    ▼  prints  DONE  job 3  50 rows  0.01s   and goes round again
```

The order matters: **the task is finished and committed before `confirm` is sent.** If the worker
dies between the two, the job is still in `taken/`, comes back after 7 seconds and runs again, which
is harmless because every task can be repeated (D58).

## The three ways a job can end

```
                       take → (id, name)
                              │
                              ▼
                     run_task(conn, name)
                     ┌────────┴─────────┐
                  worked              raised an error
                     │            (unknown name, database
                     │             down, a bug; D67)
                     ▼                  │
              confirm(id)               ▼
             ┌─────┴─────┐       print FAILED, do NOT confirm
          accepted   Rejected           │
             │      (took > 7 s)        │  the job stays in taken/ ...
             ▼           │              │  ... once its 7 s are up, the next
          DONE           ▼              │  command puts it back in waiting/
                       LATE             │  (RETRY on the server's screen) ...
                  (job is back in       │  ... and after the 3rd take it
                   the line, to run     ▼  goes to dead/  (DEAD)
                   again)             the worker has already moved on
```

| Outcome | Worker prints | Server shows | Job ends in |
|---|---|---|---|
| task worked, confirm accepted | `DONE job 3  50 rows  0.01s` | `DONE job 3 confirmed` | `done/` |
| task raised | `FAILED job 8  unknown task: foo  (not confirmed ...)` | `RETRY` on the first command after its 7 s (in practice the worker's own next `take`), twice, then `DEAD` | `dead/` after 3 takes |
| confirm came too late | `LATE job 3  confirm rejected: that job is expired and is waiting` | `RETRY job 3`: the late `confirm` itself runs `expire` first (D38), then is rejected (D60). No `DONE` | back in `waiting/`, runs again |

Two details worth knowing:
- **A late confirm on the 3rd try** finds the job already in `dead/`, so the reply is
  `that job is not taken`, not "expired" (D60, "not covered").
- **While a task runs, the worker keeps its connection open**, and the server serves one connection at
  a time (D15). So with one worker, nobody else can take the job in the meantime.

The worker has **no retry counter of its own** (D67): "not confirmed" is its only way of saying
"this didn't work", and the server's time limit and 3-try rule do the rest.

## The empty queue, and the end of the loop

```
 take → empty ──▶ --drain?  yes ─▶ stop
                      │
                      no
                      ▼
          print IDLE (once per empty stretch), sleep 1 s, take again   (D68)
```

- The server closes the connection or goes away → `ProtocolError` / `OSError` → the worker prints
  why and exits with code 1 (D70). Start it again with `make worker`; the server has kept its jobs on disk.
- Ctrl+C → `STOP`, the connection is closed.

## Where each piece lives

| File | Job | Knows about |
|---|---|---|
| `worker/client.py` | Turns `take()` / `confirm(id)` / `add(p)` into protocol lines and back (D69) | Sockets, the protocol words. Not Postgres, not tasks |
| `worker/worker.py` | The loop and its decisions: what to confirm, what to print, when to wait | `client`, `run_task`. Not the protocol words |
| `worker/tasks.py` | `run_task(conn, name)`: the 7 cleaning tasks | Postgres. Not the queue |
| `worker/enqueue.py` | Puts jobs in (`make seed`) | `client`, the task names |
