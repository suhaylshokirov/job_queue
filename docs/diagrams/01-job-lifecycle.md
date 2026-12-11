# Diagram 1: Job lifecycle

Every job is in exactly one state at a time. Commands from clients move it between states.
The server never runs a job: it only stores it, hands it out on request, and tracks what happened.

## The diagram

```
                         add
                          │
                          ▼
                  ┌───────────────┐
        ┌───────► │    WAITING    │
        │         └───────────────┘
        │                 │
        │               take
        │           (tries += 1)
        │                 │
        │                 ▼
        │         ┌───────────────┐    confirm    ┌───────────────┐
        │         │     TAKEN     │ ────────────► │     DONE      │
        │         └───────────────┘               │   (removed)   │
        │                 │                       └───────────────┘
        │       7 s limit passed, noticed
        │         at the next command
        │                 │
        │                 ▼
        │           tries < 3 ? ──── no ────►  ┌───────────────┐
        │                 │                    │  DEAD LETTER  │
        └────── yes ──────┘                    └───────────────┘
```

## States

| State | Meaning | Can a worker take it? |
|---|---|---|
| WAITING | Stored, in line, nobody is working on it | Yes, oldest first |
| TAKEN | A worker has it; the clock is running | No |
| DONE | Worker confirmed it. Gone from memory; its file stays in `done/` as a record | Gone |
| DEAD LETTER | Failed 3 times; set aside for a human to look at | No |

## Transitions

| Event | From → To | What changes on the job | Who triggers it |
|---|---|---|---|
| add | (new) → WAITING | gets a new ID, `tries = 0` | a client sends *add* |
| take | WAITING → TAKEN | `tries += 1`, deadline = now + 7 s (D26) | a worker sends *take* |
| confirm | TAKEN → DONE | dropped from memory, file moved to `done/` | the worker sends *confirm* with the ID |
| time limit passed, `tries < 3` | TAKEN → WAITING | back of the line (D10) | the server, at the start of the next command |
| time limit passed, `tries == 3` | TAKEN → DEAD LETTER | set aside for good | the server, at the start of the next command |

Every one of these events is saved to disk as a file move (diagram 5) and printed as one line on the
server's terminal (`ADD`, `TAKE`, `DONE`, `RETRY`, `DEAD`; D54).

## Rules to remember

1. **Workers pull, the server never pushes.** Adding a job does not send it anywhere.
2. **One thread means no timer.** The server only notices an expired job when a command arrives,
   so `execute` calls `expire(now)` at the start of **every** command (D4, D38). A late *confirm*
   therefore expires its own job first, and is then rejected.
3. **Only the clock moves a job backwards.** Nothing else turns TAKEN into WAITING.
4. **DONE and DEAD LETTER are final.** No command takes a job out of them.
5. **Failure is silence.** A worker never says "it failed"; it just doesn't confirm (D2, D67).
   The clock and the 3-try rule decide what happens next.

## Settled questions

| Question | Answer |
|---|---|
| Does "after three tries" mean 3 takes in total, or 1 take + 3 retries? | 3 takes in total (D5) |
| A worker confirms *after* its time ran out. Accept or reject? | Reject: `error, reason: that job is expired and is waiting` (D60). The job may already be with another worker |
| ... and if that late job was already taken again by someone else? | The late confirm succeeds, because the job is in `taken` again: at-least-once, so every task must be safe to run twice (D2, D58) |
| What does *take* reply when nothing is WAITING? | `empty` (D37) |
| What does *confirm* reply for an unknown, finished or dead ID? | `error, reason: that job is not taken` (D33) |
| On restart, what happens to jobs that were TAKEN? | They stay TAKEN with a fresh 7 s deadline (D20) |
