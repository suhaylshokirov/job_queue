# Diagram 3: Big picture

The server is four parts. `main.rs` sits in the middle and is the only part that talks to the
others. `protocol`, `queue` and `storage` never call each other.

## The diagram

```
          producer        worker A        worker B      any program: the test scripts, nc, ...
              │               │               │
              └───────────────┼───────────────┘
                              │
                 TCP: one line per command,
                      one line per reply
                              │
┌─────────────────────────────┼─────────────────────────────┐
│ job_queue server            │              (one thread)   │
│                             ▼                             │
│              ┌─────────────────────────────┐              │
│              │           main.rs           │              │
│              │  server loop: reads lines,  │              │
│              │  calls the parts, replies   │              │
│              └──────────────┬──────────────┘              │
│                             │                             │
│          ┌──────────────────┼──────────────────┐          │
│          │                  │                  │          │
│     parse/format    add/take/confirm     save changes     │
│          ▼                  ▼                  ▼          │
│   ┌─────────────┐    ┌─────────────┐    ┌─────────────┐   │
│   │ protocol.rs │    │  queue.rs   │    │ storage.rs  │   │
│   │  parse and  │    │  waiting,   │    │ move job    │   │
│   │ format text │    │ taken, dead │    │ load files  │   │
│   └─────────────┘    └─────────────┘    └──────┬──────┘   │
│                                                │          │
└────────────────────────────────────────────────┼──────────┘
                                                 ▼
                                          ┌─────────────┐
                                          │ logs/queue/ │
                                          │   (disk)    │
                                          └─────────────┘
```

## What each part does, and what it must not do

| Part | Does | Never |
|---|---|---|
| `main.rs` | Opens the queue folder, rebuilds the queue, listens on the TCP port, handles one connection at a time, and for each line: parse → run → save → reply | Contains queue rules or text formats |
| `protocol.rs` | Turns a text line into a `Command` (add with payload, take, confirm with ID) or an error; turns a `Reply` into a text line | Touches the queue, the network or files |
| `queue.rs` | The three trays from [diagram 2](02-data-in-memory.md): add, take, confirm, and moving expired jobs. Reports **what changed** | Touches the network, files, or reads the clock itself |
| `storage.rs` | Moves a job's `job_<id>.log` file between `waiting/`, `taken/`, `done/` and `dead/` for each change; at startup, reads the folders back so `main` can rebuild the queue | Knows about clients or commands |

The queue gets the current time passed in (`now`) instead of reading the clock. That lets your
tests say "pretend 31 seconds passed" instead of actually waiting 31 seconds.

## One command, start to finish

What `main.rs` does with each line it reads, e.g. `take`:

1. **Read** a line from the connection.
2. **Parse** it with `protocol` into a `Command`. If it doesn't parse, reply with an error and go to the next line.
3. **Expire**: ask `queue` to move overdue taken jobs back to waiting (or to dead). It reports what changed.
4. **Run** the command on `queue`. It returns the answer (e.g. job 7 and its payload) and what changed.
5. **Save** every change from steps 3 and 4 with `storage`, and make sure it's on disk.
6. **Reply**: format the answer with `protocol` and write it to the connection.

Saving happens **before** replying. A reply is a promise ("your job is stored"), so it must
not be sent until the change would survive a crash.

## Startup

1. `storage` reads every `job_<id>.log` file in `logs/queue/` and deletes leftover `job_<id>.tmp` files.
2. `main` hands the jobs to `Queue::restore`, ending in the same state as before the shutdown.
3. Only then does `main` start listening on the TCP port.

[Diagram 5](05-startup-and-restart.md) covers this in detail.

## Two different "logs"

- **`logs/queue/`**: the storage folders. One `key=value` file per job, used to rebuild the queue.
- **Terminal messages**: for a human watching the server (D54). Events go to stdout, one line per
  saved change with the counts after it, e.g.
  `12:04:06  RETRY  job 7   timed out, back to waiting   waiting 3 | taken 1 | done 5 | dead 0`.
  `monitor.rs` builds them; `main` prints them after the save and before the reply. Errors go
  to stderr (`eprintln!`). Nothing reads them back.
