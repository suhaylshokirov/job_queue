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

### Q21. Why do we need `self` in `use std::io::{self, BufRead, BufReader, Write};`? (2026-12-10)

**`self` inside the braces means "the module itself".** The line is shorthand for two imports:

```rust
use std::io;                          // the `self` part: brings the name `io`
use std::io::{BufRead, BufReader, Write};   // the other three, by their own names
```

Without `self`, the line would import only `BufRead`, `BufReader` and `Write`. The name `io`
would not exist in `main.rs`.

**Why we need the name `io`.** `main.rs` writes `io::Result<()>` in the signature of
`handle_client`. Remove `self` and the compiler says: `failed to resolve: use of undeclared crate
or module 'io'` (E0433). The three traits and the struct are used by their plain names
(`BufReader::new`, and `BufRead`/`Write` only need to be in scope for `.lines()` and `writeln!`), so
they don't need `io::` in front.

**Why we write `io::Result` and don't import `Result`.** `std::io::Result<T>` is a shortcut for
`Result<T, io::Error>`. If we imported it directly with `use std::io::Result`, it would hide the
normal `Result` in the whole file, and `Result<Command, String>` would stop compiling. Writing
`io::Result` keeps the two apart and shows where the error comes from.

**Alternative:** drop `self` and write `std::io::Result<()>` in full. It works, but it's longer.

**For the 1-1:** "`self` in a `use` list imports the module's own name, so `use std::io::{self, ..}`
is `use std::io;` plus the others. I need it to write `io::Result` in `handle_client`."

## Networking (TCP)

### Q11. What do I need to know about TCP in Rust? (2026-12-09)

**What TCP gives you.** A reliable, ordered *stream of bytes* between two programs. Bytes arrive
in the order they were sent, or the connection breaks. It does **not** keep message boundaries:
one `write` can arrive as two pieces, and two writes can arrive glued together. So a protocol
needs *framing*. Ours is "one command per line, ending in `\n`" (D32). Never assume one read is
one command.

**The two roles.**
- The server *binds* to an address (`IP:port`) and *listens*. `127.0.0.1` = this machine only;
  `0.0.0.0` = every network interface.
- A client *connects* to that address. For each client the server's `accept` gives back a
  **new** socket just for that client. The listening socket stays and keeps accepting.

**The types (all in `std::net`, no crates).**
- `TcpListener::bind(addr) -> io::Result<TcpListener>`: fails if the port is taken or not allowed.
  Binding to port `0` lets the OS pick a free port; `local_addr()` tells you which. Handy for tests.
- `listener.accept() -> io::Result<(TcpStream, SocketAddr)>`: blocks until a client arrives.
  `listener.incoming()` is the same thing as an endless iterator of `io::Result<TcpStream>`.
- `TcpStream`: one connection. It implements `Read` and `Write`, and so does `&TcpStream`, which
  is how you can read and write the same connection without cloning it.
- Dropping a `TcpStream` closes the connection. There is no `close()`.

**Reading lines.** A raw `read` returns whatever bytes happen to be there, so wrap the stream in
`BufReader` and read whole lines:
- `read_line(&mut String)` keeps the `\n` and returns `Ok(0)` when the client has closed the
  connection (end of file). That `Ok(0)` is how you notice a client left.
- `.lines()` gives `io::Result<String>` per line, with `\n` and `\r\n` removed. `telnet` sends
  `\r\n`, `nc` sends `\n`; `lines()` copes with both.
- Bytes that aren't valid UTF-8 come back as an `Err` (`ErrorKind::InvalidData`), not a panic.

**Writing.** Use `write_all` (or `writeln!`), not `write`: `write` may send only part of the
bytes and tells you how many, `write_all` loops until everything is sent. `TcpStream` itself is
unbuffered, so nothing is held back. If you wrap it in a `BufWriter` you must `flush()`.

**Blocking.** `accept`, `read_line` and `read` all *wait* until something happens. With one
thread (D15) the server is stuck inside whichever call it's in. Other clients that connect
meanwhile are not refused: the OS finishes the connection and holds them in a queue (the
*backlog*), and they sit there until we call `accept` again. A client that connects and says
nothing blocks everyone: `set_read_timeout(Some(Duration))` makes the read give up with an
error (`WouldBlock` on Linux/macOS, `TimedOut` on Windows). A zero `Duration` is itself an error.

**Errors are normal.** Clients vanish: `ConnectionReset`, `BrokenPipe` (writing to a closed
connection), a timeout. Rust ignores the `SIGPIPE` signal, so a write to a dead client returns
`Err` instead of killing the process. That is why D16 says no `unwrap()` on socket I/O: a
function like `handle_client(stream, &mut queue) -> io::Result<()>` uses `?`, and `main` matches
on the result, prints it to stderr and goes on to the next client.

**Ownership fits neatly.** The `Queue` lives in `main`, outlives every connection, and is lent
as `&mut Queue` to one connection at a time. One thread means no `Arc` or `Mutex`. Those only
appear if we do the "several clients with threads" extra.

**Restarts.** On Unix, std sets `SO_REUSEADDR` when binding a listener, so after killing and
restarting the server you can bind the same port again at once (Part 4 tests rely on this).

**Trying it by hand.** Start the server, then `nc 127.0.0.1 <port>` and type a line.
`printf 'TAKE\n' | nc 127.0.0.1 <port>` is a one-shot version.

**Shape of the server (what step 19 builds):**
1. `bind` once.
2. Loop over `incoming()`; a failed accept is logged, not fatal.
3. For each stream: read a line, `expire(now)` (D4), parse (`protocol.rs`), call the queue, write
   one reply line.
4. Stop that client on EOF or on any error; go back to step 2.

**For the 1-1:** "TCP is an ordered byte stream with no message boundaries, so we frame with
newlines and read through a `BufReader`. `read_line` returning `Ok(0)` means the client closed.
Reads block, so one thread serves one client at a time. Socket errors are values, not panics, so
we use `?` and never `unwrap()`. Dropping the `TcpStream` closes it."

### Q20. What is `nc`, and why did the second client get nothing until the first one left? (2026-12-10)

**`nc` (netcat)** is a small command-line TCP client. `nc 127.0.0.1 4747` opens a connection to
that address, sends what you type (stdin) into the socket, and prints what comes back (stdout).
It knows nothing about our protocol, so it's a bare stand-in for a real client: whatever bytes you
type go out, one `\n`-ended line at a time. (`nc -l <port>` does the opposite and listens.)

**What you saw, and why.** With the echo server:
1. Client A connects. `accept` returns, `handle_client` starts and sits in `lines()`, waiting.
2. Client B connects. The **OS** completes the TCP handshake for us and parks B in the listen
   *backlog*, so `nc` shows no error. But our code only calls `accept` again after
   `handle_client` returns, so B is not served yet.
3. Anything B types is received by the OS and stored in the socket's buffer. Our code can't read
   it yet.
4. A closes. `lines()` hits end of file, `handle_client` returns, the `for` loop asks for the next
   connection, and gets B. `lines()` then reads everything B had already typed, and the echoes
   all arrive at once.

Nothing was lost, and nothing was broken. This is the single-threaded design (D15) working as
described in Q11: one client at a time, the rest wait in line.

**Why it matters for the queue.** A worker that connects and sits idle blocks every other worker.
Options: a read timeout (`set_read_timeout`), or threads (the stretch goal, which would also need
`Arc<Mutex<Queue>>`).

**For the 1-1:** "`nc` is a plain TCP client. The second client's connection is accepted by the
OS and waits in the backlog, but my loop only calls `accept` again when `handle_client` returns,
so it is served after the first one disconnects."

### Q22. What are `TcpListener`, `TcpStream`, `BufReader`, `BufRead` and `Write`? (2026-12-10)

Two **structs** (things that hold data), one wrapper struct, and two **traits** (sets of abilities).

**`TcpListener` (struct): the server's doorway.** It is bound to an address (`127.0.0.1:4747`)
and waits for clients. It carries no conversation itself. `incoming()` / `accept()` hand out a
new `TcpStream` for each client that connects. Made once, in `main`.

**`TcpStream` (struct): one connection to one client.** Bytes you read from it come from the
client, and bytes you write to it go to the client. It implements the `Read` and `Write` traits,
and so does `&TcpStream`. Dropping it closes the connection. Made once per client.

**`BufReader` (struct): a reading wrapper with a buffer.** `BufReader::new(&stream)` wraps
anything that can be read. A raw `TcpStream` gives you only "whatever bytes have arrived", with no
idea where a line ends. `BufReader` pulls a big chunk from the socket into memory and then hands
it out from there, so you can ask for a whole line. It also saves work: reading one byte at a time
straight from the socket would be one system call per byte.

**`BufRead` (trait): the "read line by line" abilities.** It is implemented by `BufReader`, and
it is where `read_line` and `lines()` are defined. `BufReader` is the **thing**; `BufRead` is
what it **can do**. A trait's methods work only if the trait is in scope, so without
`use std::io::BufRead` the call `reader.lines()` fails with E0599 ("no method named `lines`
found"), even though `BufReader` is imported.

**`Write` (trait): the "send bytes out" abilities.** It provides `write`, `write_all`, `flush`
and the `write!` / `writeln!` macros. `TcpStream`, `&TcpStream`, `File`, `Stdout` and `Vec<u8>`
all implement it. `writeln!(writer, "{}", line)` needs `Write` in scope. Without it: E0599
("cannot write into `&TcpStream`", help: trait `Write` is not in scope).

```
client ──bytes──► TcpStream ──► BufReader ──(BufRead: lines())──► our String lines
client ◄─bytes─── TcpStream ◄── writeln!(writer, ..)  (Write)
```

**Not imported: `Read`.** We never call `read` ourselves, only through `BufReader`, so we don't
need the trait in scope.

**For the 1-1:** "`TcpListener` waits for clients and gives out a `TcpStream` per connection.
`BufReader` wraps the stream with a buffer, and its `BufRead` trait gives me `lines()`. `Write`
gives me `writeln!` to answer. Traits have to be imported to use their methods."

### Q23. What arguments does `writeln!` take? (2026-12-10)

```rust
writeln!(writer, "{}", line)?;
//       ^^^^^^  ^^^^  ^^^^
//       1. where to write   2. format string   3. values for the {} (zero or more)
```

1. **Destination.** Anything with a `write_fmt` method, which in practice means a type that
   implements `Write` (`&TcpStream`, `File`, `Stdout`, `Vec<u8>`). The macro expands to roughly
   `writer.write_fmt(format_args!(...))`. Because that is a method call, `writer` is borrowed and
   not moved, so the loop can reuse it. `&mut self` is why `let mut writer = &stream` needs `mut`.
2. **Format string.** Must be a string **literal**, written in the source. It can't be a variable:
   `writeln!(writer, line)` doesn't compile. Each `{}` is replaced by the next value. A value can
   also be named inside the braces: `writeln!(writer, "{line}")` is the same as ours.
3. **Values.** One per `{}`, in order. Their types need `Display` (for `{}`) or `Debug` (for `{:?}`).

**Differences from its relatives:**
- `println!(..)` is the same without the destination, and always writes to stdout.
- `format!(..)` is the same without the destination, and returns a `String` (Q16).
- `write!` is the same as `writeln!` but doesn't add the `\n`.
- `writeln!(writer)` with only the destination writes just a newline.

**It adds `\n`, not `\r\n`.** That matches our protocol (D32), and `nc` and `lines()` handle it.

**Return value.** `io::Result<()>`: writing to a client can fail (they left, `BrokenPipe`). That
is why we put `?` after it and don't ignore it.

**For the 1-1:** "`writeln!(dest, "format", values..)` is like `println!` but writes into any
`Write` value and returns an `io::Result`. It adds a newline, borrows the destination, and the
format string has to be a literal."

### Q24. What does `eprintln!` do? (2026-12-10)

`eprintln!("client error: {e}");` is `println!` that writes to **stderr** (standard error)
instead of stdout (standard output). The arguments are the same as `println!`: a format string
literal, then values. It adds a `\n`. `eprint!` is the same without the newline.

**Why a second stream.** Every program starts with two output streams. Stdout is for the
program's normal output; stderr is for errors and diagnostics. In a terminal they both show on
screen, but they are separate pipes, so they can be redirected apart:

```
cargo run > out.txt        # normal output goes to the file, errors still show on screen
cargo run 2> err.txt       # the reverse
```

So if a program's real output is piped into another program, error messages don't get mixed into
that data. Our server prints no normal output, so both uses of `eprintln!` in `main` are
diagnostics: `client error: ...` and `accept failed: ...`.

**What it does not do.** It prints in the terminal where the server is running. The client
never sees it. A reply to a client goes through `writeln!(writer, ..)` on the `TcpStream`
(Q23).

**In `main`:** `Err(e)` holds an `io::Error`. `{e}` prints it with `Display`, e.g.
`Connection reset by peer (os error 104)`. This is how D16 handles a bad client: report it, then
carry on with the next one.

**For the 1-1:** "`eprintln!` is `println!` for stderr. Errors go to the second stream so they
can be redirected separately from normal output. I use it to log client and accept failures
without stopping the server."

### Q25. The two `use` lines of `main.rs` in three layers: what it is, how Rust does it, what it does in our project (2026-12-10)

```rust
use std::net::{TcpListener, TcpStream};
use std::io::{self, BufRead, BufReader, Write};
```

`use` itself only shortens a path (Q9). All six names come from `std`, so the project stays
std-only. More detail on each: Q11 (TCP), Q21 (`self`), Q22 (the five types).

| Name | What it is | How Rust does it | In our project |
|---|---|---|---|
| `TcpListener` | A server socket: waits at an address for clients to connect | Struct. `bind(addr)` returns `io::Result<TcpListener>`; `incoming()` is an endless iterator of `io::Result<TcpStream>` | `main` makes one on `127.0.0.1:4747` and loops over `incoming()` |
| `TcpStream` | One live connection: a reliable, ordered byte stream in both directions | Struct that implements `Read` and `Write` (so does `&TcpStream`). Dropping it closes the connection | `handle_client` takes it by value; when the function returns, the client is disconnected |
| `io` (via `self`) | The std module for input and output of every kind | Gives the name `io`, used for `io::Result<T>` = `Result<T, io::Error>` | The return type of `handle_client`; `?` passes `io::Error` up to `main`, which logs it |
| `BufReader` | A buffer between you and the source, because TCP has no message boundaries | Generic struct wrapping anything readable: `BufReader::new(&stream)` | Lets us read a command one line at a time (D32) |
| `BufRead` | The ability to read up to a delimiter, e.g. a line | Trait implemented by `BufReader`; defines `read_line` and `lines()`; must be in scope | `reader.lines()` in the `for` loop; one line is one command; the loop ends at EOF |
| `Write` | The ability to send bytes out | Trait with `write_all`, `flush`; `writeln!` needs it in scope | `writeln!(writer, ..)` sends the reply line (soon `reply.to_line()`) |

**Flow in `handle_client`:** client bytes → `TcpStream` → `BufReader` → `lines()` (`BufRead`) →
(step 17: `parse` → `Queue`) → `writeln!` (`Write`) → `TcpStream` → client.

**For the 1-1:** "`TcpListener` accepts clients, and each one is a `TcpStream`. I wrap it in a
`BufReader` and use `BufRead::lines()` to get one command per line, and `Write` to answer. `io` is
there for `io::Result`. Everything is from `std`."

### Q26. Why `if let Err(e) = handle_client(..)` in `main`? Is there a simpler way? (2026-12-10)

`handle_client` returns `io::Result<()>`. On success the `Ok` holds `()`, which is nothing, so
there is nothing to use. We only care about the `Err` case. `if let` is a `match` for exactly that:

```rust
if let Err(e) = handle_client(stream, &mut queue) {
    eprintln!("client error: {e}");
}
// same as:
match handle_client(stream, &mut queue) {
    Ok(()) => {}
    Err(e) => eprintln!("client error: {e}"),
}
```

**The shorter-looking options, and why not:**
- `handle_client(..).unwrap();` is the shortest, but one client's `ConnectionReset` would panic
  and kill the server for everyone. D16 says no `unwrap()` on socket I/O.
- `handle_client(..)?;` needs `main` to return a `Result`, and the first bad client would end the
  `for` loop and the program. Same problem.
- `let _ = handle_client(..);` compiles with no warning, but it throws the error away unseen.
  Calling it with no `let` gives a `#[must_use]` warning (Q8).
- `handle_client(..).unwrap_or_else(|e| eprintln!("client error: {e}"));` works and is one line,
  but reads worse than `if let`.

**Why `if let` and not `match`:** the `Ok` arm would be empty. Use `if let` when only one case
needs code, and `match` when every case does. The outer `match stream { Ok(..) => .., Err(..) => .. }`
stays a `match` because both arms do something.

**What if `Ok` carried a value (`io::Result<u64>`) and we wanted to use it?** Adding an `else` is
not enough. `if let Err(e) = r { .. } else { .. }` binds only `e`; the `else` branch has no name
for the `u64`. Same the other way round: `if let Ok(n) = r { .. } else { .. }` binds `n` but not
`e`. When both cases need their value, use `match`, which binds in every arm:
`match r { Ok(n) => println!("{n}"), Err(e) => eprintln!("{e}") }`.

**For the 1-1:** "`if let Err(e) = ..` handles only the error case, because `Ok(())` carries
nothing. `unwrap` or `?` would stop the whole server because of one bad client, so I log the
error and go on to the next one."

### Q27. Can `match` replace `if let` / `if else`? (2026-12-10)

**`if let`: always yes.** `if let PATTERN = value { A } else { B }` is shorthand for
`match value { PATTERN => A, _ => B }`. Anything you write with `if let` you can write with `match`;
`if let` just saves the empty or catch-all arm.

**Plain `if cond { A } else { B }`: also possible, but not worth it.** `cond` is a `bool`, and
`match cond { true => A, false => B }` compiles and does the same thing. It is longer and says
nothing extra, so use `if` for yes/no conditions.

**When `match` is the better tool:**
- Several variants or values, each with its own code (`Command::Add`, `Take`, `Confirm`: step 18).
- Every arm needs the data inside the variant (`Ok(n)` and `Err(e)`, Q26).
- You want the compiler to check you covered every case. A `match` must be **exhaustive**: a
  missing variant is a compile error (E0004). `if let` skips this check, which is also why it
  suits "I only care about one case".
- Ranges and guards: `n if n > 5 => ..`, `1..=3 => ..`.

**Catch-all arm:** `_ => ..` matches everything left over. It silences the exhaustiveness
check, so adding a new variant later won't warn you. Prefer naming the variants when you can.

**For the 1-1:** "`if let` is a `match` with one arm and a catch-all. I use `match` when several
cases need code or need the inner values, and the compiler checks I handled all of them."

## Strings and lifetimes

### Q12. What is `&'static str`? (2026-12-10)

**The pieces.** `str` is text stored somewhere; you never hold it directly. `&str` is a borrowed
view of text that something else owns (like `line: &str` in `parse`). `String` owns its text on
the heap and can grow. `'static` is a lifetime label: the borrowed text stays valid for the
whole run of the program.

**Why a literal is `'static`.** The text you write in quotes (`"missing payload"`) is placed
inside the compiled program itself. It exists from start to end and nothing can free it, so a
reference to it can never dangle.

**Why `Reply::Error` holds a `&'static str`.** A borrow must say who owns the text and how long
it lives. In a function signature Rust fills that in (the returned `&str` borrows from the
argument). Inside an `enum` or `struct` there is no argument, so plain `Error(&str)` fails with
`missing lifetime specifier`. Two fixes: name a lifetime (`Reply<'a>`, `Error(&'a str)`), which
spreads to every use of `Reply`; or say `'static`, "this text lives forever", so a `Reply`
stands alone. Our reasons are literals, so `'static` is true and much simpler.

**Why `parse` also returns it.** (Tested with `rustc`: plain `&str` would compile in `parse`
alone.) But `main` will put the reason straight into `Reply::Error(reason)`, which needs
`'static`. A plain `&str` from `parse` would be tied to `line` and could not be stored there.

**What would break.** `Err(format!("unknown command {}", word))` builds a `String` at runtime.
That is not `'static`, so it won't compile with this type. You would change the type to
`Result<Command, String>` and `Reply::Error(String)`.

**For the 1-1:** "A reference stored in a struct or enum needs a lifetime. Our error texts are
literals that live for the whole program, so `&'static str` lets `Reply` carry them without a
lifetime parameter."

### Q13. What does `#[derive(Debug, PartialEq)]` do, and why are they together? (2026-12-10)

**`derive`** asks the compiler to write a standard `impl` of a trait for our type. Without it we
would write by hand what the compiler can generate. You list the traits in the brackets.

**`PartialEq`** gives `==` and `!=`. Derived: two values are equal when they are the same
variant and all their fields are equal. `Confirm(7) == Confirm(7)` is true, `Confirm(1) ==
Confirm(2)` is false, `Take == Confirm(1)` is false. Without it: error E0369, "binary operation
`==` cannot be applied to type `Command`". "Partial" is a maths word, not "half-implemented"
(it matters for floats, where `NaN != NaN`).

**`Debug`** gives `{:?}` formatting: `Confirm(7)` prints as `Confirm(7)`. Without it: error
E0277, "`Command` doesn't implement `Debug`".

**Why together.** They are separate traits. We list both because `assert_eq!(a, b)` needs both:
`==` to compare, and `Debug` to print `left` and `right` when they differ. Missing either one is
a compile error in the tests. (The type's fields must have the traits too: `String` and `u64`
do.)

**For the 1-1:** "`derive` makes the compiler write the trait impl. `PartialEq` gives `==`,
`Debug` gives `{:?}`. `assert_eq!` needs both, so the tests don't compile without them."

### Q14. Why is `#[derive(Debug, PartialEq)]` written twice, once for `Command` and once for `Reply`? Could one at the top cover both? (2026-12-10)

**An attribute applies to the one item right after it.** `#[derive(...)]` is glued to the next
`enum` (or `struct`), and only that one. Rust has no "derive for everything below" form. Each
type is its own thing and gets its own list of traits.

**Why not one at the top.** The two types need not have the same traits. A type with an `f64`
field could not derive `Eq`; a type that holds a `File` could not derive `Clone`. Writing it per
type keeps the choice per type. Here both need the same two (the tests compare and print both),
so the lines look like copies.

**What would happen with one at the top.** It would attach to `Command` only. `Reply` would have
no `PartialEq`/`Debug`, and `assert_eq!(Reply::Empty.to_line(), ...)` would still work (it
compares `String`s) but anything comparing a `Reply` itself would fail with E0369.

**Ways to avoid repeating it.** A `macro_rules!` that wraps both enums can do it, but for two
types the repetition is cheaper than the macro. Leave it.

**For the 1-1:** "A `derive` attribute applies only to the item right after it, so each type
lists its own traits. They can differ per type; here both need `Debug` and `PartialEq` for tests."

### Q15. Why `Reply`, and why did we choose `String` over `&'static str` for the error? (2026-12-10)

**Why `Reply` exists.** The `Queue` returns Rust values (`u64`, `Option<(u64, String)>`, `bool`).
The client needs lines of text (`ok 5`, `job 5 send email`, `empty`, `error not taken`). `Reply`
sits between them: one variant per kind of answer, and `to_line` turns it into text. `Command`
is what the client's line means, `Reply` is what the server's answer means. It is not used yet
because the code that connects `parse`, the queue and the socket (the `main.rs` loop) is not
written. The text stays in the protocol file (D12, D33), so changing `ok 5` to `OK 5` touches
one file, and the reply text can be tested without a socket.

**Why `&'static str` was an option.** A reference in an enum must say how long its text lives.
`'static` says "the whole program". Our reasons are string literals, which already live that
long, so it is true and costs nothing, and it avoids a lifetime parameter on `Reply`. We don't
"need" it to live forever; `'static` is just the simplest promise that is true.

**Why we chose `String` (D35).** A `String` owns its text, so there is no lifetime to explain.
Cost: one small allocation per bad command. Bonus: messages can be built at runtime.
Changes: `Error(String)`, `Result<Command, String>`, and `Err(String::from("..."))`.

**For the 1-1:** "`Reply::Error` holds a `String` because a `String` owns its text, so `Reply`
doesn't borrow from anything and needs no lifetime. A `&'static str` would also work for our
literal messages, but it needs lifetime rules I didn't need here."

### Q16. What does `format!` do, and why not just `String::from`? (2026-12-10)

**`format!`** works like `println!`, but instead of printing it returns a `String`.
`format!("ok {}", 5)` gives the `String` `"ok 5"`. Each `{}` is replaced by the next argument.

**`String::from`** only converts one existing piece of text into a `String`. It cannot insert
anything. `String::from("ok")` is fine. `String::from("ok", id)` does not compile (it takes one
argument), and `String::from(id)` fails too because `u64` is not text.

**So the rule in `to_line`:** a fixed text with nothing to fill in (`Empty`, `Confirmed`) uses
`String::from("empty")`. A text with a value in it (`Added(id)`, `Job(id, payload)`,
`Error(reason)`) uses `format!`.

**Without `format!`** we would build the string by hand: `let mut s = String::from("ok "); s.push_str(&id.to_string());`.
Same result, more steps, and it gets worse with three parts like `job <id> <payload>`.

**For the 1-1:** "`format!` builds a `String` from a template and values, like `println!` that returns
instead of printing. `String::from` only converts a fixed `&str`, so I use it for replies with no
values and `format!` for replies that include an id or payload."

### Q17. Why does `parse` take `&str` and return `Result`? (2026-12-10)

**`&str` in.** `parse` only reads the line, so it borrows it. A `String` parameter would take the
line away from the caller. `&str` accepts literals (the tests) and `&line` from a `String` (`main`),
so one signature covers both. The only copy is `rest.to_string()` inside `Command::Add`, because
the `Command` must outlive the line.

**`Result` out.** The client can send anything, so parsing can fail. `Ok(Command)` means the line
was valid; `Err(reason)` means it wasn't and says why. `Option` would lose the reason (D33 wants one).
`panic!` would crash the server for everyone (D16: a bad command gets an `error` reply and the
connection stays open). A `Command::Invalid` variant mixes "what was asked" with "it was wrong".
`Result` is the standard "might fail" type, and the compiler makes the caller handle `Err`.

**For the 1-1:** "`parse` borrows the line as `&str` because it only reads it. It returns `Result`
because the input can be bad: `Ok` is the command, `Err` is the reason, so the server can reply with
an error instead of crashing."

### Q18. Why `unwrap_or` and not `unwrap()`? What is `?`? (2026-12-10)

**`unwrap_or`.** `split_once(' ')` returns `Option<(&str, &str)>`: `Some((before, after))` if there
is a space, `None` if not. `take` is a valid command with no space, so `None` is normal input.
`unwrap()` panics on `None`; one `take` would crash the client's handler. `unwrap_or(default)`
uses a fallback instead. Ours is `(line, "")`: the whole line is the command word, nothing after
it. It takes **one** argument, so the pair needs its own parentheses: `unwrap_or((line, ""))`.

**`?`.** After a `Result` (or `Option`), `x?` means: on `Ok(v)` give me `v` and continue; on
`Err(e)` return `Err(e)` from this function now. It only works inside a function that returns a
`Result` (or `Option`), with a matching or convertible error type. We don't use it in `parse`:
`str::parse::<u64>` fails with `ParseIntError` but `parse` returns our own `String` reason, so
`match` lets us swap in our message. It will appear in I/O code (`stream.write_all(..)?`).

**For the 1-1:** "`unwrap` would panic when there is no space, as in `take`, which is valid, so I
give `unwrap_or` a default. `?` returns the error early to the caller instead of handling it here."

### Q19. What does `rest.parse::<u64>()` do, and why that odd syntax instead of `parse(u64)`? (2026-12-10)

**What it does.** `parse` is a method on `&str` that tries to read the text as another type. With
`u64` it turns `"7"` into `7`. It returns `Result<u64, ParseIntError>` because the text may not be a
number: `"abc"`, `"-1"` (a `u64` can't be negative), `"1 2"` and `""` all give `Err`. Our `match`
maps `Ok(id)` to `Command::Confirm(id)` and `Err(_)` to our own message (the `_` means "there is an
error value but I don't need it").

**Why `::<u64>` and not `(u64)`.** Parentheses hold *values* (exist while the program runs); angle
brackets hold *types* (used by the compiler while building). `u64` is a type, so it goes in `< >`,
like `Vec<String>`. `parse` is generic: `fn parse<F>(&self) -> Result<F, ..>`; `::<u64>` fills in `F`,
and the compiler builds the `u64` version. The `::` (the "turbofish") is needed in expressions
because `parse<u64>()` would read as the comparison operators `<` and `>`. In type positions
(`Vec<u64>`, `Result<..>`) no `::` is needed.

**Without the turbofish:** `let id: u64 = rest.parse().unwrap();` — the variable's type tells
`parse` what to make. In a `match` there's no variable, so we write the turbofish.

**Typo we hit:** `rest::parse::<u64>()` (path) vs `rest.parse::<u64>()` (method call on a variable).

**For the 1-1:** "`parse::<u64>()` reads the text as a `u64`. The type goes in angle brackets because
it's a type argument, not a value. It returns a `Result` since the text may not be a number, and I
`match` on it to build the command or my own error message."

## Stretch: storage and several queues

### Q20. Do several queues need multithreading? (2026-12-11)

**No. Several *clients* need it; several queues don't.** One thread can hold a
`HashMap<String, Queue>`. `take emails` looks up the `emails` queue, runs, and the next command
runs after it. Each command takes microseconds, so in practice every queue is served "at the same
time".

**Threads are needed when several programs stay connected at once.** Our server serves one client
until it disconnects (D15), so a worker that stays connected blocks everyone else, even with just
one queue. That's what threads fix: one thread per connection.

**For the 1-1:** "Queues are data and connections are work. More queues just means a `HashMap`.
More connections at once means threads."

### Q21. Besides JSON, how else can a job be stored in a file? (2026-12-11)

Three options for the std library only:
1. **`key=value`, one per line** (chosen). Read with `.lines()` + `split_once('=')`. It splits at
   the first `=` only, so an `=` in the payload is fine.
2. **One line, space-separated**, like `jobs.log`: `7 1 1765459200 - send email`. Compact but hard to read.
3. **Hand-written JSON**. Everyone knows it, but `"` and `\` inside a payload must be escaped, and
   reading it back needs a parser that walks the text character by character.

**Why no escaping is needed for 1:** a payload arrives as one TCP line, so it can never contain a
newline. Escaping exists for characters that would break the format, and in `key=value` the only
such character is `\n`, which can't appear.

**For the 1-1:** "A format needs escaping only if the data can contain the separator. Our separator
is the newline, and a payload is one line, so it never does."

### Q22. What format is a `.job` file, and how is it created? (2026-12-11)

**Plain text; `.job` is a name we chose.** On Linux a file's ending is only part of its name, and
nothing reads it. Inside are the `key=value` lines (Q21). We use `.job` so startup can tell job
files from leftover `*.tmp` files, and so `ls taken/` reads as "these jobs are taken".

**How one is created (e.g. `add`, job 7):**
1. Build the text in a `String` (`format!`, `push_str`), one `key=value` per line.
2. Write it to `waiting/7.tmp`: `File::create`, `write_all`, `sync_all()`.
3. `fs::rename("waiting/7.tmp", "waiting/7.job")`. The job exists from this moment.

**Why the `.tmp` step:** a rename is all-or-nothing, but writing isn't. A crash during the write
leaves only a broken `.tmp`, which startup deletes, so a `.job` file is never half-written.

**For the 1-1:** "`.job` is just a name I chose. The file is plain text, one `key=value` per line. I write
it as `.tmp` first and rename it, so a `.job` file is never half-written."

**Update (step 34, D53):** the files are now named `job_<id>.log`, and temp files `job_<id>.tmp`.
Same text inside; only the name changed.

### Q23. How does the folder storage work, start to finish? (2026-12-11)

**The idea:** a job's state is the folder its file is in. A change to a job is a file moving
between `waiting/`, `taken/`, `done/` and `dead/`.

**One command:** `queue.rs` changes memory and records `Change`s. `storage.rs` turns each one
into a move (one `fs::rename`), then an update (write `<id>.tmp`, `sync_all`, rename over
`<id>.job`, sync the folder). Only then does `main` reply.

**A crash:** a half-written `.tmp` is deleted at startup. A move without its update leaves the
job in the right folder with fields one step behind. Nothing that got a reply is lost.

**Startup:** read every `.job` file, refuse anything broken, delete `.tmp` files, sort
`waiting` by `(queued, id)`, give taken jobs a fresh deadline, `next_id` = highest id + 1.

**Drawing:** four folders in a row with labelled arrows (the job's life); a zoom-in on one
arrow (move, then tmp + rename); the startup flow. See diagram 05.

**For the 1-1:** "The folder is the state, the file is the job's story. Every change is a rename,
and a rename can't half-happen. So a crash leaves either the old state or the new one."

### Q24. What else could we have done instead of one `<id>.job` file per job? (2026-12-11)

**Other names for the same file:**
- `7` or `7.txt`: works the same, but startup can't tell job files from other files.
- `000007.job` (zero-padded): `ls` lists jobs in id order (`10.job` otherwise sorts before `2.job`).
- `1765459200-7.job` (time first, like Maildir): the name gives the line order, so no `queued=` is
  needed. Cost: `confirm 7` can't find `taken/7.job` directly; it has to search the folder.

**Other layouts:**
- **One file per job, state as a field** (`state=taken`), all in one folder: every change is one
  tmp + rename, with no move-then-update window. Cost: `ls` no longer shows the state.
- **One file per state** (`waiting.txt`, `taken.txt`): a move rewrites two files, and two
  separate writes can't be made all-or-nothing together.
- **A snapshot**: after every command, write the whole queue to `state.txt` through tmp + rename.
  Simple and atomic, but it rewrites everything on every command, and per-job history is gone.
- **Keep the log, one per queue** (`logs/emails/jobs.log`): the smallest change that answers
  "which queue?", but still hard to read.
- **Log + snapshot** (what databases and Redis do): fast appends, a snapshot now and then so
  startup doesn't replay forever. Two mechanisms to explain.
- **Binary records / a database**: unreadable, or not std-only.

**Why `<id>.job` in a folder per state:** every command finds its file by id in one step,
`ls` shows the state, and each step is a rename. It's close to Maildir (`tmp/`, `new/`, `cur/`),
the mail format that has used rename-between-folders since the 1990s.

**For the 1-1:** "I name files by id because every command names a job by id: `confirm 7`
goes straight to `taken/7.job`. The order of the line is a field, not the name."

### Q25. With several queues, how are job ids given out? (2026-12-11)

**Option 1: one counter per queue.** Each queue starts at 1, so a job is known by
(queue, id): `confirm emails 1`. This is how GitHub numbers issues: every repo has an issue #1.
`Queue` keeps its own `next_id`, so `queue.rs` doesn't change. Cost: every command, `confirm`
included, must name the queue, and the same id means different jobs in different queues.

**Option 2: one counter for the whole server.** Ids are unique everywhere: emails gets 1, 3, 4
and images gets 2, 5. `confirm 7` still works without a queue name, because job 7 is in only one
queue. Startup: `next_id` = highest id in *all* queue folders + 1. Cost: `next_id` moves out of
`Queue` into whatever holds all the queues, so `add` gets the id from outside.

**Not worth it:** text ids like `emails-1` (u64 changes to String everywhere), random ids (no
UUID in std, and they're hard to read).

**Either way:** a queue name becomes a folder name, so allow only letters, digits, `_` and `-`.
Otherwise `add ../../home x` would write outside `logs/`.

**For the 1-1:** "An id has to be unique within whatever you use to look the job up. If
`confirm` names only the id, the ids must be unique across the whole server."

### Q26. Can a queue be called anything? What are real queues used for? (2026-12-11)

**Almost anything.** A queue name is a label that the program adding jobs and the workers taking
them agree on. It names a *kind of work*. Only the characters are limited (letters, digits, `_`,
`-`), because the name becomes a folder (Q25).

**Real examples:** `password_reset`, `welcome_email`, `sms`, `push_notifications`;
`thumbnails`, `video_transcode`, `pdf_invoices`, `csv_export`; `payments`, `refunds`,
`shipping`, `fraud_check`; `webhooks` (calling other companies' servers, which often fail, so
retries matter); `search_index`, `analytics_events`, `nightly_report`, `cleanup`; CI builds,
deploys, backups, ML training; printers (the original "print queue"). Some teams name queues by
priority instead: `critical`, `default`, `low`.

**Why several queues and not one:** so a slow job doesn't hold up a fast one (a 10-minute video
blocks a password-reset email that should take one second); so different workers can serve
different queues (video on a big machine, emails on a small one); and so each kind of work can
have its own priority and retry rules.

**For the 1-1:** "Separate queues exist so slow work can't block fast work, and so each kind of
work gets the right workers."

### Q27. Isn't sending an email just a function call? Why a queue? (2026-12-11)

**It is a function call. The queue changes *who* calls it and *when*.** Without a queue, the
web server calls `send_email()` while the user waits. With a queue, the web server only does
`add welcome_email bob@x.com` (fast, saved on disk) and replies at once. A separate worker
program does `take`, calls the same `send_email()`, then `confirm`.

**The payload is a description of the work, not the work:** "send a welcome email to bob". The
worker knows how to do it.

**What that buys:**
- **The user doesn't wait** for a slow mail server.
- **Failures are retried.** Mail server down, worker crashed: no `confirm`, so after the time
  limit the job goes back to waiting (Part 2), and it survives a restart (Parts 4–5).
- **Spikes are smoothed out.** 10,000 signups in a minute become 10,000 waiting jobs, and the
  workers go at their own pace instead of the server opening 10,000 connections at once.
- **The parts are separate.** The web server doesn't need to know how email works, and you can
  add more workers without touching it.

**When a plain function call is fine:** it's fast, it can't really fail, and nobody waits for it.

**For the 1-1:** "A queue turns 'do it now, here' into 'it will be done, somewhere, even if
something crashes'. The function is the same; what changes is when, where, and how many tries."

### Q28. Why are the times in the job files such long numbers? (2026-12-11)

**They are Unix time: whole seconds since 1 January 1970, 00:00 UTC.** About 57 years have
passed since then, so the number is around 1.8 billion. `created=1796990009` is
Fri Dec 11 16:53:29 2026; read one by hand with `date -d @1796990009`.

**Where it comes from:** `storage::now_secs()` does
`SystemTime::now().duration_since(UNIX_EPOCH)` and keeps `.as_secs()` as a `u64`.
`duration_since` returns a `Result` because the clock could be set before 1970; then we save 0.

**Why this format (D49):**
- **Easy to subtract:** `confirmed - taken` is how long the worker took.
- **Survives a restart:** it is the computer's real clock. The deadlines in `queue.rs` use
  `Instant`, which only means something inside one running process, so it can't be saved. That's
  why taken jobs get a fresh deadline after a restart (D20).
- **Nothing to parse:** no time zones, no date format. std can't format dates, and we use no crates.

**For the 1-1:** "`SystemTime` is the wall clock and can be saved; `Instant` only measures time
inside one run, and never goes backwards."

### Q29. Which parts of the project live on the stack, and which on the heap? (2026-12-11)

**Rule of thumb:** a value whose size is fixed at compile time and that only lives as long as
one function call goes on the **stack**. Anything that can grow, or whose size is only known
at run time (text, lists, maps), keeps a small fixed-size **header** where it is declared and
puts its contents on the **heap**. The server has one thread, so it has one stack.

**On the stack (sizes measured on 64-bit Linux):**
- `main`'s locals: `queue: Queue` (136 bytes: `next_id` 8 + `VecDeque` 32 + `HashMap` 48 +
  two `Vec`s 24 each), `monitor`, `storage`, `listener`, `stream` (a `TcpStream` is 4 bytes:
  just the OS's socket number) and the `client` String header.
- `handle_client`'s frame: `reader` (the `BufReader` struct), `writer` (a pointer),
  the `line` String header, `changes` (Vec header), `reply`. The `&mut Queue` parameters are
  8-byte pointers back into `main`'s frame.
- Plain numbers like `id`, `tries`, `now`, the `bool` from `confirm`.

**On the heap:**
- The **contents** of the three collections: the `VecDeque`'s slots of `Job`s (40 bytes each),
  the `HashMap`'s table of `(u64, Taken)` (`Taken` is 56 bytes), `dead`'s `Job`s, and the
  `changes` list.
- **Every String's bytes**: each payload, the `line` being read, error messages,
  the client address, the folder path in `Storage`.
- The `BufReader`'s 8 KiB buffer, and the `tries` table in `Monitor`.

So a `Job` is never on the stack while it sits in the queue: it lives *inside* the
`VecDeque`'s heap block and points at a *second* heap block holding its payload text.

**Neither:** string literals like `"logs/queue"` or `"that job is not taken"` are baked into
the program file and loaded read-only. `String::from(...)` copies them onto the heap.

**What the commands do to memory:**
- `add`: `parse` makes the payload String (heap). It moves into the `Job`, and
  `payload.clone()` makes a second heap copy for `Change::Add`. That copy is freed when
  `changes` goes out of scope at the end of the loop iteration.
- `take`: `pop_front` moves the 40-byte `Job` out of the heap onto `take`'s stack frame,
  then it is moved into a `Taken` and into the `HashMap`'s heap table. Only the 40 bytes are
  copied; the payload's bytes never move. `job.payload.clone()` makes the copy that goes into
  `Reply::Job`, which is freed after the reply is written.
- `confirm`: `taken.remove` hands back the `Taken`, `Some(_)` drops it, and its payload's
  heap block is freed right there. No garbage collector: Rust frees when the owner goes away.

**Freeing:** a stack frame disappears when its function returns. A heap block is freed when
the value that owns it is dropped (end of scope, or replaced). That's why the queue lives in
`main`: `main` never returns while the server runs, so its stack frame and everything it owns
on the heap stay alive.

**For the 1-1:** "The `Queue` itself is a 136-byte struct on `main`'s stack. The jobs and
their payloads are on the heap, because the line can grow to any length. Moving a job between
waiting and taken copies 40 bytes; the payload text never moves."
