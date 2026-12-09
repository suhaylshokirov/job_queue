# Learning notes

Every question I asked while building the queue, with its answer. Newest at the bottom.
Decisions referenced as D1, D2… are in [decisions.md](decisions.md).

---

## Time limits and retries

### Q1. What does a 30-second time limit mean? Does a job have 30 seconds to be taken? (2026-12-08)

No. A job can sit in `waiting` for as long as it likes, because nothing times out there.
The clock starts when a worker **takes** the job: from then on, that worker has the time
limit to **confirm** it.

```
add ──► waiting ──take──► taken ──confirm──► gone (done)
         (no clock)       │ deadline = now + TIME_LIMIT
                          │
                          └─ no confirm by the deadline ──► back of waiting
                                                            (or dead after 3 tries)
```

What it protects against: a worker takes a job and then crashes or loses its connection, so it
never confirms. Without a deadline the job would stay in `taken` forever. With one, it goes back
into the line and another worker can try it.

Choosing the number: if it's too short, slow but healthy workers lose their jobs. If it's too
long, a job held by a crashed worker waits that long before anyone retries it. We picked
2 seconds (D26).

### Q2. Do the 3 tries all happen inside one time limit? (2026-12-08)

No. **Each take gets its own fresh time limit**, so the tries are spread out over time:

```
take #1  (tries = 1)  deadline = now + limit  ── no confirm ──► back of waiting
          ... waits in line ...
take #2  (tries = 2)  deadline = now + limit  ── no confirm ──► back of waiting
          ... waits in line ...
take #3  (tries = 3)  deadline = now + limit  ── no confirm ──► dead
```

- The clock restarts on every take because `take` sets `deadline = now + TIME_LIMIT` using
  that take's `now`. That's why the deadline lives in `Taken`, not in `Job` (D9).
- `tries` lives in `Job`, so it's carried along each time the job moves between trays and is
  never reset. That's how the third take knows it's the last.
- It's 3 **takes** in total (D5), so 2 *re*-tries after the first attempt.

A confirm at any point ends it: the job is gone, whatever `tries` was.

### Q3. So the whole thing takes 3 × the limit overall? (2026-12-08)

That's the **minimum**, and only if everything happens instantly. In practice it's longer:

1. **Time in line between takes.** A timed-out job goes to the *back* of `waiting` (D10). The
   time it spends waiting in line isn't counted, because only taken time has a clock.
2. **Expiry is noticed late.** There's no timer (D4). `expire(now)` only runs when the next
   command arrives. If no client sends anything for 5 minutes after a deadline, the job sits
   in `taken` for those 5 minutes.

```
total = 3 × TIME_LIMIT (taken time)
      + time waiting in line between takes
      + delay until a command arrives after each deadline
```

Each worker gets a guaranteed time limit with the job, but the total has no upper bound.

---

## Ownership and memory

### Q4. Why does copying the `u64` need no `.clone()`, while the `String` does? (2026-12-08)

It comes down to what the value looks like in memory.

**A `u64` is just 8 bytes, and those 8 bytes are the whole value.** Copying the bytes gives a
second, fully independent number. Rust lets that happen silently: the type implements the
`Copy` trait. So do integers, `bool`, `char`, floats, and tuples made only of those.

```rust
let id = job.id;   // 8 bytes copied; job.id is still there and still usable
```

**A `String` is two pieces:**

```
stack (inside Job)                heap
┌─────────────────┐               ┌───────────────────┐
│ ptr ────────────┼──────────────►│ "write an essay"  │
│ len = 14        │               └───────────────────┘
│ capacity = 14   │
└─────────────────┘
```

Copying just the three stack fields would give two `String`s pointing at the **same** heap text.
Both would think they own it, and when both were dropped, each would free it: a double free.
So for a `String` Rust gives you two options:

- **Move** (the default): `let p = job.payload;` transfers ownership, and `job.payload` can no
  longer be used.
- **Clone** (explicit): `job.payload.clone()` allocates *new* heap memory and copies the text in,
  so each `String` owns its own text.

`.clone()` has to be written out because it costs something (an allocation plus a copy), and a
plain `=` never secretly does that work. A type that owns heap memory (anything that implements
`Drop`) can't be `Copy`.

**In `take`:** `let payload = job.payload;` without `.clone()` would move the `String` out of
`job`. `job` would then be only partly there, and it couldn't go into `Taken` as a whole. The
compiler stops that. Copying the `u64` leaves `job` whole.

**For the 1-1:** "`u64` is `Copy`, so assigning it copies the bits and the original stays valid.
`String` owns heap memory, so assigning it moves ownership. To keep the original you
`.clone()`, which allocates a new copy."

### Q5. Why are some types stored on the stack and others on the heap? (2026-12-08)

**The rule: the stack only holds things whose size is known at compile time.**

**The stack** is one block of memory per thread. Each function call gets a "frame" on top of it
for its local variables, and the frame is thrown away when the function returns.
- Allocating is nearly free: the stack pointer just moves by a size the compiler already knows.
- Freeing is automatic and instant when the function returns.
- The catches: every frame's layout is fixed at compile time, the stack is small (about 8 MB on
  the main thread, often 2 MB on other threads), and nothing in a frame outlives its function.

**The heap** is a big shared pool. You ask the allocator for a block of any size at run time,
and the block stays until its owner gives it back.
- It's slower: finding a free block takes work, and so does returning it.
- But the size can be decided at run time and can change, and the data can outlive the
  function that created it.

**Why `String`, `Vec`, `VecDeque` and `HashMap` use the heap:** their length isn't known at
compile time and can grow (`push_back`, `insert`). A frame can't have a slot that changes
size. So these types are split in two:
- a small **fixed-size handle** (pointer, length, capacity) that lives wherever the value lives;
- the **variable-size contents** on the heap.

`u64`, `bool`, `Instant`, `Duration`, and structs or tuples made only of those have a fixed
size and no heap part at all.

**Watch out: "on the stack" is about where a *value* lives, not about its type.** In our queue:

```rust
let mut q = Queue::new();   // q's handles (for waiting and taken) are on main's stack
q.add(String::from("x"));   // the Job is put into waiting's buffer, which is on the HEAP
```

Each `Job` in `waiting` (its `id`, its `tries`, and the `String` handle for `payload`) sits
inside `VecDeque`'s heap buffer, so even that `u64` is on the heap. The text of `payload` is
in a *second* heap block that the `String` handle points to. A value goes wherever its owner
puts it. Inside a collection, that means the heap.

**Who frees heap memory?** The owner, when it's dropped. That's the ownership system's real
job: with exactly one owner per heap block, Rust knows exactly when to free it. This needs no
garbage collector, and you can't forget to free or free twice. (`Box<T>` is the explicit way
to put a single value on the heap: you'd use it for big values, or for recursive types whose
size would otherwise be infinite.)

**For the 1-1:** "The stack holds values whose size is known at compile time and that are freed
when the function returns. Anything whose size is only known at run time, or that can grow, like
`String` or `Vec`, keeps a small fixed-size handle (pointer, length, capacity) where the value
lives, and its contents on the heap. The handle's owner frees that heap memory when it's
dropped."

## Collections

### Q6. Why does `taken.get(&job_id)` need the `&` when `job_id` is just a `u64` that could be copied? (2026-12-08)

You're right that copying a `u64` would be cheap and harmless. The `&` isn't there because of
`u64`. It's there because `get` is written **once, for every possible key type**:

```rust
pub fn get<Q>(&self, k: &Q) -> Option<&V>
where K: Borrow<Q>, Q: Hash + Eq + ?Sized
```

`k: &Q` means "a reference to a key", and that's fixed. Rust doesn't write a second version of
`get` that takes the key by value just for `Copy` types.

**Why a reference is the right choice for all key types:** think of a map whose keys are
`String`. If `get` took the key by value, every lookup would *move* your `String` into `get`,
and you'd lose it after one lookup (or have to `.clone()` it every time). A lookup only needs to
*look at* the key, hash it, and compare it, so a borrow is enough.

**Bonus from `Borrow<Q>`:** with `String` keys you can look up with a plain `&str`:
`map.get("abc")`. You don't need to build a `String` just to search. That's what the `Q` is for.

**Compare with `insert(k: K, v: V)`:** this one takes the key **by value**, because the map has
to *store* it and therefore must own it. The rule of thumb:
- the map keeps the key → by value (`insert`);
- the map only looks at the key → by reference (`get`, `contains_key`, `remove`, `map[&key]`).

So for `u64` the `&` costs nothing and changes nothing. It's just the shape the one generic
method has.

**For the 1-1:** "`get` borrows the key because a lookup only has to read it, and the method is
generic over every key type. With a `String` key, taking it by value would move it away.
`insert` takes the key by value because the map stores it and needs to own it."

## Time

### Q7. What is `deadline` in `Taken`: the time to confirm, or the time to be taken? (2026-12-09)

It's the limit for **confirming**. `deadline` is an `Instant` (a point in time), not a
`Duration`. `take` sets `deadline = now + TIME_LIMIT`, so a job taken at 10:00:00 with a
2-second limit has a deadline of 10:00:02.

- **Time spent in `waiting` has no limit** (D26). The clock starts only when a worker takes the
  job, and every take gets a fresh `TIME_LIMIT`.
- **Part 2:** `expire(now)` checks whether `now` has reached a taken job's `deadline`. If so the
  job goes back to `waiting`, or to `dead` after 3 tries.
- **Why it lives in `Taken`, not `Job`:** a waiting job has no deadline yet (D9).
- **Why store an `Instant`:** it compares directly with the `now` the caller passes in, so tests
  can fake time with `now + TIME_LIMIT`.

**For the 1-1:** "`TIME_LIMIT` is how long a worker gets; `deadline` is the moment that runs
out, `now + TIME_LIMIT` at the time of the take. Only taken jobs have one."

## Functions and return values

### Q8. Can we call `queue.add(...)` without saving the `u64` it returns? (2026-12-09)

Yes. A returned value you don't use is simply **dropped** at the end of the statement. Rust
accepts that without a warning for most types, so `queue.add(String::from("write an essay"));`
compiles and runs fine. The job is still added; only the returned `id` is thrown away.

- **Why it's safe here:** `u64` is `Copy` and owns nothing, so dropping it has no effect.
  Nothing leaks and nothing is left dangling.
- **When we do want it:** tests that check the id (`assert_eq!(q.add(...), 1)`) or need it for a
  later call (`let job_id = queue.add(...)`, then `queue.confirm(job_id)`).
- **Types that warn:** `Result` and `Option`-like types marked `#[must_use]` give a compiler
  warning if you ignore them, because ignoring an error is usually a bug. `u64` isn't marked, so
  there's no warning.
- **Explicit ignore:** `let _ = queue.add(...);` says "I know it returns something and I don't
  need it". Not needed for `u64`, but it is the usual way to silence a `#[must_use]` warning.

**For the 1-1:** "An unused return value is dropped at the end of the statement. It's fine for
`u64`; for `Result` the compiler warns because of `#[must_use]`."

## Modules and visibility

### Q9. How do packages, crates, modules and `pub` fit together? (2026-12-09)

Four words, one idea each. Using our project:

- **Package:** the whole project folder with a `Cargo.toml`. Cargo builds packages.
- **Crate:** one thing the compiler builds. Ours is a *binary crate* whose root file is
  `src/main.rs`. `std` is also a crate (one we don't have to build).
- **Module:** a named box *inside* a crate, used to group code and control who can see it.
  `queue` is a module.
- **Path:** how you name something: `std::time::Duration`, `queue::Queue`.

**`mod queue;` in `main.rs`** means "this crate has a module called `queue`; its code is in
`src/queue.rs`". Without that line, `queue.rs` isn't compiled at all. Files don't join the crate
by existing, only by being declared with `mod`.

**Privacy:** everything is private by default. Private means "visible inside the module where it
is defined, and inside that module's children". Two consequences in our code:
- `main.rs` is *outside* `queue`, so it can't see `Queue` or `Queue::new` until they are `pub`.
- `mod tests` is a *child* of `queue`, so it can see private items, including `q.next_id`. That's
  what `use super::*` is for: `super` is the parent module.

**`pub` is per item:** `pub struct Queue` makes the type visible; its fields stay private unless
each is marked `pub`. Same for methods: `pub fn add` is separate from `pub struct`.

**`use` is only a shortcut** for a path, so you can write `Duration` instead of
`std::time::Duration`. It doesn't load or enable anything.

**For the 1-1:** "A file is part of the crate only once it is declared with `mod`. Everything is
private to its module and that module's children; `pub` opens an item to outside code, one item
at a time. `use` just shortens a path."

### Q10. Can I put `pub` next to `impl`? (2026-12-09)

No. `pub impl Queue { ... }` is a compile error (E0449: "visibility qualifiers are not
permitted here"). The compiler's own note says: "place qualifiers on individual impl items
instead".

- An `impl` block isn't an item that other code names or imports. It just attaches methods to a
  type, so there is nothing for `pub` to make visible.
- Visibility lives on each method: `pub fn new`, `pub fn add`, and so on. A method with no `pub`
  stays private to the module.
- So `pub struct Queue` + `impl Queue { pub fn new() ... }` is the right shape.

**For the 1-1:** "`impl` blocks take no visibility. `pub` goes on the type and on each method
separately."
