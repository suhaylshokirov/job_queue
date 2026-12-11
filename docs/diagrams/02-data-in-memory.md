# Diagram 2: Data in memory

The queue keeps one collection per state (the "three trays"). A job's state is simply
**which collection it is in**. Every state change is a Rust *move* of the job from one
collection to another.

## The shapes

```
Queue
├── next_id: u64                      the ID the next added job gets (starts at 1, only goes up)
├── waiting: VecDeque<Job>            the line: take from the front, add to the back
├── taken:   HashMap<u64, Taken>      looked up by ID on confirm
├── dead:    Vec<Job>                 set aside after 3 failed tries
└── changes: Vec<Change>              what happened since main last asked (D41)

Job                                   Taken
├── id:      u64                      ├── job:      Job       (the job itself, moved in)
├── payload: String                   └── deadline: Instant   (now + 7 s, set by take)
└── tries:   u32

Change  (pub enum: one per thing that happened to the queue)
  Add(id, payload) | Take(id) | Confirm(id) | Retry(id) | Dead(id)
```

**`changes` is how the queue gets saved without touching files (D13, D41).** Every operation
pushes a `Change`. After each command, `main` calls `drain_changes()`, which hands the list over
and leaves it empty, and passes it to `storage` (the folders) and then `monitor` (the terminal).

**What is `pub` (D30):** `Queue` and `Change`, and the methods `new`, `restore`, `add`, `take`,
`confirm`, `expire`, `is_expired`, `drain_changes`. `Job` and `Taken` are private, so nothing
outside `queue.rs` can build a job in the wrong state.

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

| Operation | Moves | Who owns the job afterwards | Change recorded |
|---|---|---|---|
| add | new `Job` created → pushed to the back of `waiting` | `waiting` | `Add(id, payload)` |
| take | popped from the front of `waiting` → wrapped in `Taken` → inserted into `taken` | `taken` | `Take(id)` |
| confirm | removed from `taken` → goes out of scope | nobody: **dropped, its `String` is freed** | `Confirm(id)` |
| time limit passed, tries < 3 | removed from `taken` → pushed to the back of `waiting` | `waiting` | `Retry(id)` |
| time limit passed, tries ≥ 3 | removed from `taken` → pushed to `dead` | `dead` | `Dead(id)` |

Moving a `Job` copies only the small struct: the ID, the try count, and the `String`'s
pointer, length and capacity. The payload's bytes on the heap stay exactly where they are.

## How the code handles the tricky bits

- **Removing while looping.** `expire` can't remove from `taken` while it loops over it: the
  loop holds a shared borrow, and `remove` needs a mutable one. So it loops twice: first it
  collects the expired IDs into a `Vec`, then it removes them one by one.
- **Several jobs expiring at once.** They go to the back of `waiting` in `HashMap` order, which is
  arbitrary. That's harmless, because they expired together anyway.
- **`take` replies with the job's ID and a *copy* of the payload** (`payload.clone()`, D27). The job
  itself stays in `taken`, which owns it.
- **`take` on an empty line.** `pop_front()?` returns `None` straight away, and nothing is recorded.
  `main` replies `empty` (D37).
- **`confirm` doesn't need the job back.** It returns `bool` (D29). When it's `false`, `main` asks
  `is_expired(id)`, which looks for the ID in `waiting` with `tries > 0`, to choose between
  "expired" and "not taken" (D60).
