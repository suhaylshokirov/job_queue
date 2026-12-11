"""The worker: take a job, run the task named in its payload, confirm it (D66).

    python worker/worker.py [--host 127.0.0.1] [--port 4747] [--drain]
"""
import argparse
import sys
import time

from client import ProtocolError, QueueClient, Rejected
from db import connect
from tasks import run_task

POLL_SECONDS = 1   # how long to wait when the queue is empty (D68)


def log(kind, text):
    """One line per event, with a UTC clock like the server's lines (D54)."""
    print(f"{time.strftime('%H:%M:%S', time.gmtime())}  {kind:<7} {text}", flush=True)


def work_once(client, conn):
    """Take one job and handle it. Returns what happened: "idle", "done", "failed" or "late".

    A task that fails is NOT confirmed (D67): the job stays taken, its time limit runs out,
    and the server retries it or sets it aside. ProtocolError and OSError are not caught here:
    they mean the connection is no good (D70)."""
    job = client.take()
    if job is None:
        return "idle"
    job_id, task_name = job
    log("TAKE", f"job {job_id}  {task_name}")

    started = time.monotonic()
    try:
        rows = run_task(conn, task_name)
    except Exception as error:   # any failure, even a bug in a task, must not stop the worker
        log("FAILED", f"job {job_id}  {error}  (not confirmed: the server will retry)")
        return "failed"
    seconds = time.monotonic() - started

    try:
        client.confirm(job_id)
    except Rejected as error:
        log("LATE", f"job {job_id}  confirm rejected: {error}")
        return "late"
    log("DONE", f"job {job_id}  {rows} rows  {seconds:.2f}s")
    return "done"


def run(client, conn, drain=False, sleep=time.sleep):
    """Work until stopped; with drain=True, stop when the queue is empty. `sleep` is a parameter
    so tests don't have to wait."""
    was_idle = False
    while True:
        result = work_once(client, conn)
        if result != "idle":
            was_idle = False
            continue
        if drain:
            return
        if not was_idle:
            log("IDLE", "nothing waiting")   # once per empty stretch, not once per second
            was_idle = True
        sleep(POLL_SECONDS)


def main(argv):
    parser = argparse.ArgumentParser(description="Take jobs from the queue and run them.")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=4747)
    parser.add_argument("--drain", action="store_true", help="stop when the queue is empty")
    args = parser.parse_args(argv[1:])

    try:
        conn = connect()
        client = QueueClient(args.host, args.port)
    except OSError as error:
        print(f"can't reach the server at {args.host}:{args.port}: {error}", file=sys.stderr)
        return 1
    except Exception as error:   # psycopg's own errors
        print(f"can't reach the database: {error}", file=sys.stderr)
        return 1

    log("START", f"connected to {args.host}:{args.port}" + ("  (drain)" if args.drain else ""))
    try:
        run(client, conn, drain=args.drain)
    except (ProtocolError, OSError) as error:
        print(f"lost the server: {error}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        log("STOP", "stopped by the user")
    finally:
        client.close()
        conn.close()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
