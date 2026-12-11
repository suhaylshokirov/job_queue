# The worker loop over TCP — Implementation Plan

> **This project's workflow:** each task is one `docs/todo.md` step (43 to 46), with one commit per
> step and no `Co-Authored-By` trailer. Ask before pushing. Claude writes the Python and explains
> each step. Never commit `src/` changes that aren't part of a task: the user may have Rust work in
> progress. Tests first.

**Goal:** a Python worker that loops `take` → `run_task` → `confirm` against the Rust server.

**Architecture:** `client.py` (protocol text over a socket) + `worker.py` (the loop and its decisions) + `enqueue.py` (put jobs in). The server and `tasks.py` don't change.

**Tech stack:** Python 3.12 std (`socket`, `threading`, `unittest`), the existing `psycopg` connection, Make.

**Spec:** `docs/superpowers/specs/2026-12-11-worker-loop-design.md` (D66 to D70).

## Task 43: `client.py` (`worker/client.py`, `worker/test_client.py`)

Tests first, using a fake server (a thread on `127.0.0.1`, port 0, that sends scripted replies and
records the lines it receives):
- `add("hello world")` sends `add hello world`, gets `ok 7`, returns `7`.
- `take()` on `job 7 normalize_type` returns `(7, "normalize_type")`; a payload with spaces stays whole.
- `take()` on `empty` returns `None`.
- `confirm(7)` on `confirmed!` returns `None`; on `error, reason: that job is expired and is waiting` raises `Rejected` with that reason.
- A server that closes the connection without a reply raises `ProtocolError`; so does an unknown reply word.

Then `client.py`. Commit: `feat: a TCP client that speaks add, take and confirm (D69)`.

## Task 44: the loop (`worker/worker.py`, `worker/test_worker.py`)

Tests first, with a fake client (scripted `take` results, records `confirm` calls) and the `netflix_test` database:
- a job `normalize_type` → the task ran (the `type` column is filled) and `confirm` was called with its ID; result `"done"`.
- an unknown task name → no `confirm`, result `"failed"`, no exception.
- a task that raises → no `confirm`, result `"failed"`.
- `confirm` raising `Rejected` → result `"late"`, no exception.
- `take` returning `None` → result `"idle"`.
- `run(..., drain=True)` over three scripted answers (`job`, `job`, `None`) stops after the empty one, with a fake `sleep` that must not be called.
- `run(...)` without drain calls the fake `sleep(1)` on `None`.

Then `worker.py` with `work_once`, `run`, `main` (`--host`, `--port`, `--drain`). `main` exits 1 with a clear message if the server or database can't be reached or the connection drops. Commit: `feat: the worker loop: take, run the task, confirm only on success (D66 to D68)`.

## Task 45: seeding and Make shortcuts (`worker/enqueue.py`, `Makefile`)

- `enqueue.py [payload…]` adds each payload (default: the 7 names from `TASKS`) and prints `ok <id>`.
- `make seed`, `make worker`, `make worker-drain`. `.PHONY` and `make test-worker` stay as they are.
- By hand: `make fresh` in one terminal, `make db-load db-reset seed worker-drain` in another; check `make db-show` and `make status`.
- An end-to-end script `scripts/worker.sh`: starts the real server on a throwaway folder, seeds the 7 tasks plus one bad name, runs the worker with `--drain`, and checks that 7 jobs are in `done/` and the bad one is retried (`tries=3` in `dead/` after about 25 s). `make worker-try`. Commit: `feat: seed the queue and run the worker with make (D66)`.

## Task 46: documentation

- `docs/decisions.md` D66 to D70; `docs/todo.md` Part 8 ticked and "Now:" moved.
- `docs/diagrams/07-worker-loop.md` (one job through the worker) and `docs/diagrams/08-whole-system.md` (every piece, for the user's architecture drawing).
- Commit: `docs: the worker loop and the whole system on one page (D66 to D70)`.
