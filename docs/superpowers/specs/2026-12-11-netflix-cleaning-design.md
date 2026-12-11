# Netflix cleaning tasks — design

Date: 2026-12-11. Status: approved 2026-12-11.
Decisions: D56 to D59, D61 to D64.

## Why

A demo where the queue does real work. A messy CSV of Netflix titles is cleaned up and loaded
into PostgreSQL. Each cleaning task is one job: `add normalize_countries`, `add fill_nulls`, …
A Python worker takes a job, runs that task against the database, and confirms it. The mentors
see the jobs move in the server terminal (D54) and the clean table fill up in Postgres.

What the user has to defend in the 1-1s is the architecture, what happens at each step, and the
Rust code. The Python worker only has to be explainable at the level of "what does this step do".

## Scope of this part

The data side only: the CSV, the tables, the one-time loader, the cleaning tasks, and a way to run
one task by hand. **Not in this part:** the worker loop that talks TCP (`take` → run → `confirm`).
That comes next and only needs to call `run_task(name)` from here.

## Goals

- `data/netflix_titles.csv`: 50 rows, dirty on purpose, in ways each task can fix.
- Postgres tables: `raw_titles` (the CSV as text), and the clean `titles` + `title_genres`.
- One Python function per task. Each one is safe to run twice (D58), works in any order (D58), and
  runs in a single transaction: a crash halfway changes nothing.
- Run any task by hand: `python3 worker/run_task.py normalize_countries`.
- Tests for the cleaning rules that don't need a database.

## Non-goals

- Changing the Rust server. Nothing in `src/` changes in this part.
- Several queues. All tasks go into the one queue the server has.
- A task that fails on purpose to show a job going to `dead/` (an idea for later).

## Anti-goals (failing even if it "works")

- A task that changes `raw_titles`. Then the result would depend on which tasks ran before it.
- Two tasks writing the same column. Then the result would depend on which one ran last.
- Running a task twice gives a different table (duplicate genre rows, for example).

## Approaches

- **1. `raw_titles` is never changed; each task owns some columns** ← chosen (2026-12-11).
  Each task reads only `raw_titles` and writes only its own columns of `titles`, with an
  insert-or-update on `show_id`. Its result depends only on the raw data, so running it twice
  writes the same values, and since no two tasks share a column, order can't matter. There is
  no "load" task: the clean table fills in column by column as jobs finish.
- 2. Tasks clean `raw_titles` in place, and a last `load` task copies it once every other task is
  done (otherwise it doesn't confirm and waits for a retry). Rejected: `load` can run out of its 3
  tries and end up dead, and "not confirming" ends up meaning "not yet".
- 3. One `clean_all` job. Rejected: one job means there's almost nothing to see in the demo.

## Design

### The CSV: `data/netflix_titles.csv`

Real Netflix titles, written by hand (Claude's call: hand-written, so every dirty value is
deliberate and the tests can name it). Header:

```
show_id,type,title,director,country,date_added,release_year,rating,duration,listed_in
```

`show_id` is `s1` to `s50` and is always clean: it is the key. The dirt, by column:

| Column | Dirty values in the CSV | Clean value |
|---|---|---|
| `type` | `Movie`, `movie`, `MOVIE`, `TV Show`, `tv show`, `TV` | `Movie` / `TV Show` |
| `title` | extra spaces around it | trimmed |
| `director` | empty, `N/A`, `null` | the name, or `Unknown` |
| `country` | `US`, `USA`, `usA`, `U.S.`, `United States`, `UK`, `U.K.`, `United Kingdom`, `india`, `IND`, empty… | `United States`, `United Kingdom`, `India`, …, or `Unknown` |
| `date_added` | `September 25, 2021`, `2021-09-25`, `25/09/2021`, empty | a `DATE`, or NULL |
| `release_year` | `2019`, ` 2019 `, `2019.0`, `'2019`, `unknown`, empty | an `INT`, or NULL |
| `rating` | `PG-13`, `pg-13`, empty, `N/A` | upper case, or `Not Rated` |
| `duration` | `90 min`, `90min`, `90 MIN`, `1 Season`, `3 Seasons`, empty | `duration_minutes INT` or `seasons INT` |
| `listed_in` | `Dramas, International Movies` (quoted, since it holds commas), extra spaces | one row per genre in `title_genres` |

"Null" in the raw data means any of: an empty field, `N/A`, `null`, `NULL`, `none` (one shared
helper, `is_blank`). No field contains a newline.

### Tables: `sql/schema.sql`

```sql
CREATE TABLE IF NOT EXISTS raw_titles (       -- the CSV as it is; every column TEXT
    show_id TEXT, type TEXT, title TEXT, director TEXT, country TEXT,
    date_added TEXT, release_year TEXT, rating TEXT, duration TEXT, listed_in TEXT
);

CREATE TABLE IF NOT EXISTS titles (           -- clean; each column has one owner task
    show_id          TEXT PRIMARY KEY,
    type             TEXT,   -- normalize_type
    title            TEXT,   -- fill_nulls
    director         TEXT,   -- fill_nulls
    rating           TEXT,   -- fill_nulls
    country          TEXT,   -- normalize_countries
    date_added       DATE,   -- parse_dates
    release_year     INT,    -- fix_release_year
    duration_minutes INT,    -- parse_duration
    seasons          INT     -- parse_duration
);

CREATE TABLE IF NOT EXISTS title_genres (     -- owned by split_genres
    show_id TEXT REFERENCES titles(show_id),
    genre   TEXT,
    PRIMARY KEY (show_id, genre)
);
```

A column a task hasn't run for yet is NULL. That's how you can see which tasks have run.

### The tasks: `worker/tasks.py`

| Task | Owns | What it does |
|---|---|---|
| `fill_nulls` | `title`, `director`, `rating` | trim the title; blank director → `Unknown`; blank rating → `Not Rated`, else upper case |
| `normalize_type` | `type` | `movie`/`MOVIE` → `Movie`; `tv show`/`TV` → `TV Show`; blank → `Unknown` |
| `normalize_countries` | `country` | a fixed lookup table of spellings → one name; blank → `Unknown`; unknown spelling → kept as-is, title-cased |
| `parse_dates` | `date_added` | try the three formats in turn (`11/27/2019` is month first); none match or blank → NULL |
| `fix_release_year` | `release_year` | strip spaces and `'`, read as a number, drop `.0`; not a number → NULL |
| `parse_duration` | `duration_minutes`, `seasons` | `N min` → minutes; `N Season(s)` → seasons; the other column NULL |
| `split_genres` | `title_genres` | split on `,`, trim, insert with "do nothing if already there" |

Every task has the same shape:

1. Read `show_id` plus the raw column(s) it needs from `raw_titles`.
2. Clean the whole column with a **pure pandas function** (a `Series` in, a `Series` out, no database), e.g.
   `clean_country(pd.Series(["usA"])).tolist() == ["United States"]` (D65).
3. For each row: `INSERT INTO titles (show_id, <its columns>) VALUES (...)
   ON CONFLICT (show_id) DO UPDATE SET <its columns> = EXCLUDED.<its columns>`.
   The first task to touch a row creates it, and the rest fill in their own columns.
4. Commit once at the end. Everything is one transaction, so a worker killed halfway leaves the
   tables as they were, and the retry starts clean.

`split_genres` first makes sure the `titles` row exists (`INSERT ... (show_id) ON CONFLICT DO
NOTHING`), because of the foreign key, then inserts genres with `ON CONFLICT DO NOTHING`.

`TASKS = {"fill_nulls": fill_nulls, ...}` maps a payload to its function. `run_task(conn, name)`
looks it up. An unknown name raises an error, and the worker loop (next part) will decide what
that means for the job.

**Why reading another raw column is fine:** a task may read any raw column, because `raw_titles`
never changes. The rule is only about what it **writes**.

### Loading the CSV once: `worker/load_raw.py`

Creates the tables if they're missing, then `TRUNCATE raw_titles` and copies the CSV in, in one
transaction. Running it twice gives the same `raw_titles`. It's a setup step run before adding
jobs, not a job, because every task would depend on it.

### Running by hand: `worker/run_task.py <name>`

Opens a connection, calls `run_task`, prints `normalize_countries: 50 rows`. This is enough to
try every task, in any order and more than once, before the worker loop exists.

### Database and connection

- Database `netflix` on the local Postgres 16, and a role named after the Linux user with
  `CREATEDB`. Making the role needs `sudo -u postgres` once, which the user runs by hand.
- Connection: the local socket with no password, `dbname=netflix`, which can be overridden with
  the `DATABASE_URL` environment variable.
- Python: a venv in `.venv/` (gitignored) with `psycopg` (version 3) and `pandas` (D65, the user's call)
  (Claude's call: psycopg 3 is the current driver; psycopg2 is the old one).

### Tests: `worker/test_tasks.py`

The standard library's `unittest` (Claude's call: no pytest to install). It tests the pure
`clean_*` functions against every dirty value in the table above. One more test, which needs the
database, runs every task twice in a shuffled order and checks the tables are the same as after
one run in the normal order. That's D58, proven. It uses its own database, `netflix_test`, so
running the tests never wipes the demo tables (Claude's call).

### Makefile shortcuts (D55)

`db-setup` (create the `netflix` database), `db-load` (run `load_raw.py`), `task NAME=...` (run one
task), `db-show` (print `titles`), `db-reset` (empty `titles` and `title_genres`), `test-worker`.

## New decisions (in decisions.md)

- **D61.** `raw_titles` is never changed; each clean column has exactly one owner task, which
  writes it with an insert-or-update on `show_id`. There is no load task.
- **D62.** Each task is one transaction: read raw → clean with pure functions → upsert → commit.
- **D65.** The cleaning rules use pandas, on whole columns (the user's call; amends D59 and D62).
- **D63.** Loading the CSV into `raw_titles` is a setup step, not a job.
- **D64.** A value that can't be fixed becomes NULL (typed columns) or `Unknown` (text columns).
  It never stops the task.

## Who writes what

Claude writes the Python, the SQL and the CSV, and explains each step (what it does and why it's
safe to repeat). The user doesn't rewrite the Python from a blank file: the 1-1s test the Rust code
and the architecture (D59). The rewrite-it-yourself routine stays for Rust.

## Left to the builder

- The exact 50 titles and how the dirt is spread across them (every dirty value in the table
  must appear at least once).
- The full country lookup table.
- Formatting of `db-show` output.
