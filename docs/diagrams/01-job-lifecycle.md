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
        │         time limit passed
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
| DONE | Worker confirmed it; the job is deleted | Gone |
| DEAD LETTER | Failed 3 times; set aside for a human to look at | No |

## Transitions

| Event | From → To | What changes on the job | Who triggers it |
|---|---|---|---|
| add | (new) → WAITING | gets a new ID, `tries = 0` | a client sends *add* |
| take | WAITING → TAKEN | `tries += 1`, remember when it was taken | a worker sends *take* |
| confirm | TAKEN → DONE | job is deleted | the worker sends *confirm* with the ID |
| time limit passed, `tries < 3` | TAKEN → WAITING | back in line | the server, when it checks |
| time limit passed, `tries == 3` | TAKEN → DEAD LETTER | set aside for good | the server, when it checks |

Every one of these events is also a line written to the log file (diagram 5).

## Rules to remember

1. **Workers pull, the server never pushes.** Adding a job does not send it anywhere.
2. **One thread means no timer.** The server only notices an expired job when a command arrives,
   so it checks for expired TAKEN jobs at the start of handling each command (at least before *take*).
3. **Only the clock moves a job backwards.** Nothing else turns TAKEN into WAITING.
4. **DONE and DEAD LETTER are final.** No command takes a job out of them.

## Open questions (settle once the command text and test scripts arrive)

- Does "after three tries" mean 3 takes in total (as drawn here), or 1 take + 3 retries?
- A worker confirms *after* its time ran out and the job went to someone else. Accept or reject?
- What does *take* reply when nothing is WAITING? What does *confirm* reply for an unknown ID?
- ~~On restart, jobs that were TAKEN when the server died: back to WAITING straight away?~~
  Settled: they stay TAKEN with a fresh deadline (D20).
