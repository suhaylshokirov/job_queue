# Diagram 4: One command, start to finish

How the parts from [diagram 3](03-big-picture.md) work together over time. Time runs top to
bottom; each arrow is one call or one message. The exact command and reply text are
placeholders until the mentors' command text arrives.

## Scenario 1: a single `take`, inside the server

What `main.rs` does with one line. The numbers on the right are the six steps from diagram 3.

```
worker            main.rs          protocol            queue            storage
   │                 │                 │                 │                 │
   │ "take"          │                 │                 │                 │
   │────────────────►│                 │                 │                 │   1 read
   │                 │                 │                 │                 │
   │                 │ parse(line)     │                 │                 │
   │                 │────────────────►│                 │                 │   2 parse
   │                 │                 │                 │                 │
   │                 │ Command::Take   │                 │                 │
   │                 │◄────────────────│                 │                 │
   │                 │                 │                 │                 │
   │                 │ expire(now)     │                 │                 │
   │                 │──────────────────────────────────►│                 │   3 expire
   │                 │                 │                 │                 │
   │                 │ changes: none   │                 │                 │
   │                 │◄──────────────────────────────────│                 │
   │                 │                 │                 │                 │
   │                 │ take(now)       │                 │                 │
   │                 │──────────────────────────────────►│                 │   4 run
   │                 │                 │                 │                 │
   │                 │ job 7 + change  │                 │                 │
   │                 │◄──────────────────────────────────│                 │
   │                 │                 │                 │                 │
   │                 │ save(changes)   │                 │                 │
   │                 │────────────────────────────────────────────────────►│   5 save
   │                 │                 │                 │                 │
   │                 │ on disk         │                 │                 │
   │                 │◄────────────────────────────────────────────────────│
   │                 │                 │                 │                 │
   │                 │ format(reply)   │                 │                 │
   │                 │────────────────►│                 │                 │   6 reply
   │                 │                 │                 │                 │
   │                 │ reply text      │                 │                 │
   │                 │◄────────────────│                 │                 │
   │                 │                 │                 │                 │
   │ job 7 + payload │                 │                 │                 │
   │◄────────────────│                 │                 │                 │
   │                 │                 │                 │                 │
```

- **Step 3 runs before every command**, not only `take`. It's the only moment expired jobs
  are noticed (D4). Here nothing had expired, so it reported no changes.
- **Step 5 comes before step 6** (D14): the reply goes out only once the change is on disk.
- **If step 2 fails** (a line that isn't a valid command), `main` replies with an error
  and skips steps 3 to 5. Nothing changed, so there is nothing to save.
- **If `take` finds nothing waiting**, the queue returns "nothing" and no change. Step 5
  has nothing to save; the reply says the queue is empty.

## Scenario 2: one job's whole journey

The same thing seen from outside: the server is one box, and each client connects to it in turn.

```
producer                   server                    worker
    │                         │                         │
    │ "add resize cat.png"    │                         │
    │────────────────────────►│                         │
    │                         │                         │
    │                         │ job 7 -> WAITING        │
    │                         │                         │
    │ ok, id 7                │                         │
    │◄────────────────────────│                         │
    │                         │                         │
    │                         │ "take"                  │
    │                         │◄────────────────────────│
    │                         │                         │
    │                         │ job 7 -> TAKEN          │
    │                         │ tries 1                 │
    │                         │                         │
    │                         │ job 7, resize cat.png   │
    │                         │────────────────────────►│
    │                         │                         │
    │                         │                         │ resizes cat.png
    │                         │                         │
    │                         │ "confirm 7"             │
    │                         │◄────────────────────────│
    │                         │                         │
    │                         │ job 7 deleted           │
    │                         │                         │
    │                         │ ok                      │
    │                         │────────────────────────►│
    │                         │                         │
```

The producer and the worker never talk to each other. All they share is the job ID and the payload.

## Scenario 3: a worker crashes, the job comes back

```
worker A                   server                   worker B
    │                         │                         │
    │ "take"                  │                         │
    │────────────────────────►│                         │
    │                         │                         │
    │                         │ job 7 -> TAKEN          │
    │                         │ tries 1, due 10:00:30   │
    │                         │                         │
    │ job 7                   │                         │
    │◄────────────────────────│                         │
    │                         │                         │
    X                         │                         │   worker A crashes
                              │                         │
                              │                         │   10:00:30: deadline passes. Nothing happens:
                              │                         │   no command arrived, so nobody checks (D4)
                              │                         │
                              │ "take" at 10:00:45      │
                              │◄────────────────────────│
                              │                         │
                              │ expire: job 7 is        │
                              │ overdue -> WAITING      │
                              │                         │
                              │ take: job 7 -> TAKEN    │
                              │ tries 2                 │
                              │                         │
                              │ job 7                   │
                              │────────────────────────►│
                              │                         │
```

- The server never notices worker A crashing. It only notices that job 7 is overdue,
  and only when the next command arrives.
- Job 7 was overdue for 15 seconds before anyone checked. That's harmless: nobody could
  have taken it in between, because no command arrived.
- If worker B also fails, the third take is the last one. After that, job 7 goes to
  DEAD LETTER (D5).

## Scenario 4: the connection drops

```
 worker                    server
    │                         │
    │ "take"                  │
    │────────────────────────►│
    │                         │
    │                         │ job 7 -> TAKEN, saved
    │                         │
    X                         │   worker's connection drops
                              │
      job 7                   │
     ◄────────────────────────│   write fails: connection broken
                              │
                              │ close this connection
                              │ accept the next client
                              │
                              │   job 7 stays TAKEN; its deadline brings it back
```

- The server can't tell the difference between a worker that died and one that's slow.
  It doesn't need to: job 7 comes back through its deadline, as in scenario 3.
- **The server keeps running** (D16). A read that ends early or a write that fails closes
  that one connection, never the server.
- The same applies if a client disconnects halfway through typing a command: the half
  line is thrown away, since it never became a command.
