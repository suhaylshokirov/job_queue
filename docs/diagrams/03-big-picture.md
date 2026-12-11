# Diagram 3: Big picture

The server is five parts. `main.rs` sits in the middle and is the only part that calls the
others. `protocol`, `queue`, `storage` and `monitor` never call each other: `storage` and
`monitor` only share the `Change` type that `queue` defines.

## The diagram

```
          producer        worker A        worker B      any program: the test scripts, nc, ...
              │               │               │
              └───────────────┼───────────────┘
                              │
                 TCP: one line per command,
                      one line per reply
             (one connection at a time, D15)
                              │
┌─────────────────────────────┼────────────────────────────────────────┐
│ job_queue server            │                          (one thread)  │
│                             ▼                                        │
│              ┌─────────────────────────────┐                         │
│              │           main.rs           │                         │
│              │  server loop: reads lines,  │                         │
│              │   calls the parts, replies  │                         │
│              └──────────────┬──────────────┘                         │
│                             │                                        │
│         ┌────────────────┬──┴─────────────┬────────────────┐         │
│         │                │                │                │         │
│   parse/format   add/take/confirm   save changes     print changes   │
│         ▼                ▼                ▼                ▼         │
│  ┌──────────────┐ ┌──────────────┐ ┌──────────────┐ ┌──────────────┐ │
│  │ protocol.rs  │ │   queue.rs   │ │  storage.rs  │ │  monitor.rs  │ │
│  │  parse and   │ │   waiting,   │ │move job files│ │ one line per │ │
│  │ format text  │ │ taken, dead  │ │load at start │ │change, counts│ │
│  └──────────────┘ └──────────────┘ └──────┬───────┘ └──────┬───────┘ │
│                                           │                │         │
└───────────────────────────────────────────┼────────────────┼─────────┘
                                            ▼                ▼
                                     ┌──────────────┐ ┌──────────────┐
                                     │ logs/queue/  │ │your terminal │
                                     │    (disk)    │ │   (stdout)   │
                                     └──────────────┘ └──────────────┘
```

## What each part does, and what it must not do

| Part | Does | Never |
|---|---|---|
| `main.rs` | Opens the queue folder, rebuilds the queue, listens on `127.0.0.1:4747`, handles one connection at a time, and for each line: parse → expire + run → save → print → reply | Contains queue rules or parses text. (It does pick the wording of the two `confirm` errors, D60.) |
| `protocol.rs` | Turns a text line into a `Command` (add with payload, take, confirm with ID) or an error; turns a `Reply` into a text line | Touches the queue, the network or files |
| `queue.rs` | The three trays from [diagram 2](02-data-in-memory.md): add, take, confirm, and moving expired jobs. Reports **what changed** | Touches the network, files, or reads the clock itself |
| `storage.rs` | Moves a job's `job_<id>.log` file between `waiting/`, `taken/`, `done/` and `dead/` for each change, synced before it returns; at startup, reads the folders back so `main` can rebuild the queue | Knows about clients or commands |
| `monitor.rs` | Turns each saved `Change` into one terminal line with the counts after it (D54). Keeps its own counts and tries, so `queue.rs` didn't have to change | Decides anything: it only describes what already happened |

The queue gets the current time passed in (`now`) instead of reading the clock. The time limit
is 7 seconds (D26), and the tests say "pretend 8 seconds passed" instead of actually waiting.

## One command, start to finish

What `main.rs` does with each line it reads, e.g. `take`:

1. **Read** a line from the connection. A line with no `\n` at the end means the client vanished
   halfway through it, so it is thrown away, never run (D39).
2. **Parse** it with `protocol` into a `Command`. If it doesn't parse, the reply is an error and
   steps 3 and 4 are skipped.
3. **Expire** (inside `execute`): `queue.expire(now)` moves overdue taken jobs back to waiting, or to dead.
4. **Run** the command on `queue`. It returns the answer (e.g. job 7 and its payload). Steps 3 and 4
   both push what changed onto the queue's `changes` list.
5. **Save**: `queue.drain_changes()`, then `storage.append(&changes)`, which syncs to disk. If the save
   fails, the server stops (D43): memory and disk must never disagree.
6. **Print**: `monitor` turns each saved change into one terminal line (D54).
7. **Reply**: `reply.to_line()` from `protocol`, written to the connection.

Saving happens **before** printing and replying. A reply is a promise ("your job is stored"), so
it must not be sent until the change would survive a crash. The terminal follows the same rule, so
it never shows what the disk doesn't have.

## Startup

1. `storage::load` creates the folders if they're missing, reads every `job_<id>.log` file in
   `logs/queue/`, and only then deletes leftover `job_<id>.tmp` files. Anything broken: refuse to start.
2. `main` builds the `Monitor` (counts) and then `Queue::restore` from what was read, ending in the
   same state as before the shutdown. It prints `loaded logs/queue: waiting 2 | taken 1 | done 5 | dead 0`.
3. Only then does `main` start listening on the TCP port (`listening on 127.0.0.1:4747`).

[Diagram 5](05-startup-and-restart.md) covers this in detail.

## Two different "logs"

- **`logs/queue/`**: the storage folders. One `key=value` file per job, used to rebuild the queue.
- **Terminal messages**: for a human watching the server (D54). Events go to stdout, one line per
  saved change with the counts after it, e.g.
  `12:04:06  RETRY  job 7   timed out, back to waiting   waiting 3 | taken 1 | done 5 | dead 0`.
  `monitor.rs` builds them; `main` prints them after the save and before the reply. Errors go
  to stderr (`eprintln!`). Nothing reads them back.
