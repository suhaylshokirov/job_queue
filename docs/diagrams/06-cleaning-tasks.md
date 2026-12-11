# Diagram 6: The cleaning tasks

The demo (D56): a worker cleans a dirty Netflix CSV into PostgreSQL, and each cleaning task is a
job. This diagram is the database side: where the data sits, and which task writes which column.
The Rust server never sees any of this: the worker loop in [diagram 7](07-worker-loop.md) takes a
job, calls `run_task(conn, <payload>)` from `worker/tasks.py`, and confirms only if it returned.

## Where the data goes

```
 data/netflix_titles.csv          50 dirty rows, written by hand
          │
          │  make db-load   (load_raw.py: a setup step, not a job, D63)
          │  empties raw_titles, then COPYs the file in, as one transaction
          ▼
 ┌──────────────────────────┐
 │ raw_titles               │   every column TEXT, exactly as in the file.
 │ (read only, D61)         │   No task ever writes to it.
 └─────────────┬────────────┘
               │  every task reads from here
               ▼
        clean.py (pandas: a column in, a cleaned column out, no database)
               │
               ▼  insert-or-update on show_id, one transaction per task (D62)
```

## Who writes what (D61)

```
 task                  writes into
 ────────────────────  ───────────────────────────────────────────────
 fill_nulls        ──▶ titles.title, titles.director, titles.rating
 normalize_type    ──▶ titles.type
 normalize_countries ▶ titles.country
 parse_dates       ──▶ titles.date_added
 fix_release_year  ──▶ titles.release_year
 parse_duration    ──▶ titles.duration_minutes, titles.seasons
 split_genres      ──▶ title_genres   (one row per show_id + genre)
```

Each column has exactly **one** owner, so no two tasks ever write the same cell.

## Why order and repeats don't matter (D58)

- A task's result depends only on `raw_titles`, and `raw_titles` never changes. So running a task
  twice writes the same values the second time.
- Tasks write different columns, so one can't undo another. The first task to reach a row creates
  it (`INSERT ... ON CONFLICT (show_id) DO UPDATE SET <own columns>`); the others fill in theirs.
- `split_genres` may run first: `title_genres` points at `titles`, so it first creates the bare
  `titles` rows (`ON CONFLICT DO NOTHING`), then adds the genres.
- A column that is still NULL means its task hasn't run yet. `make db-show` shows that.
- Each task is one transaction, so a worker killed halfway leaves the tables as they were.

The test `test_twice_in_any_order_is_the_same` proves it: every task twice, shuffled two ways,
gives the same tables as one run in the normal order.

## Trying it by hand

```
make venv                             # once: .venv with psycopg and pandas
make db-setup                         # once: databases netflix and netflix_test
make db-load                          # creates the tables if needed, then CSV → raw_titles
make task NAME=normalize_countries    # prints "normalize_countries: 50 rows"
make db-show                          # only the country column is filled
make task NAME=parse_dates            # any other task, in any order, as often as you like
make db-reset                         # empty titles and title_genres, raw_titles stays
make test-worker                      # the Python tests, on netflix_test
```

`make task` runs a task **without** the queue: no server, no job. It's for trying one cleaning rule
on its own.
