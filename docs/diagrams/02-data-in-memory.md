# Diagram 2: Data in memory

The queue keeps one collection per state (the "three trays"). A job's state is simply
**which collection it is in**. Every state change is a Rust *move* of the job from one
collection to another.

## The shapes

```
Queue
├── next_id: u64                      the ID the next added job gets
├── waiting: VecDeque<Job>            the line: take from the front, add to the back
├── taken:   HashMap<u64, Taken>      looked up by ID on confirm
└── dead:    Vec<Job>                 set aside after 3 failed tries

Job                                   Taken
├── id:      u64                      ├── job:      Job       (the job itself, moved in)
├── payload: String                   └── deadline: Instant   (when its time runs out)
└── tries:   u32
```

`deadline` lives in `Taken`, not in `Job`: only a taken job has one, so a waiting or dead
job can never carry a stale deadline.

## Stack and heap

The `Queue` is a local variable in `main`, so the `Queue` struct itself sits on the stack.
Each collection is a small struct (pointer, length, capacity) that points to its storage on the heap.
Each job's `payload` text is a separate heap allocation.

```
STACK (main)                     HEAP
┌────────────────────────┐
│ queue: Queue           │
│   next_id: 5           │
│   waiting ─────────────┼────►  [ Job 3 │ Job 4 ]
│                        │          │       │
│                        │          │       └──► "send email to bob"
│                        │          └──────────► "resize a.png"
│                        │
│   taken ───────────────┼────►  { 1 → Taken { Job 1, deadline } }
│                        │                       │
│                        │                       └──► "build report"
│                        │
│   dead ────────────────┼────►  [ Job 2 ]
│                        │          │
│                        │          └──────────► "charge card 42"
└────────────────────────┘
```

## What each operation does to ownership

| Operation | Moves | Who owns the job afterwards |
|---|---|---|
| add | new `Job` created → pushed to the back of `waiting` | `waiting` |
| take | popped from the front of `waiting` → wrapped in `Taken` → inserted into `taken` | `taken` |
| confirm | removed from `taken` → goes out of scope | nobody: **dropped, its `String` is freed** |
| time limit passed, tries < 3 | removed from `taken` → pushed to the back of `waiting` | `waiting` |
| time limit passed, tries = 3 | removed from `taken` → pushed to `dead` | `dead` |

Moving a `Job` copies only the small struct: the ID, the try count, and the `String`'s
pointer, length and capacity. The payload's bytes on the heap stay exactly where they are.

## Watch out for

- **Removing while looping.** To find expired jobs you loop over `taken`, but you can't remove
  from a `HashMap` while you're iterating over it (the borrow checker will stop you).
  Collect the expired IDs first, then remove them in a second step.
- **`take` replies with the job's ID and payload, but the job stays in `taken`.** Writing the
  payload to the socket only reads it; it doesn't move it.
- **`take` on an empty line.** `pop_front` returns `None`. Decide what the reply is (see the
  open questions in [decisions.md](../decisions.md)).
