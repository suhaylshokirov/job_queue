# Netflix cleaning tasks Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.
>
> **This project's workflow:** each task is one `docs/todo.md` step (39 to 42), with one commit per
> step and no `Co-Authored-By` trailer. Ask before pushing. Claude writes the Python, SQL and CSV
> and explains each step; the user doesn't rewrite the Python (D59). Never commit `src/` changes
> that aren't part of a task: the user may have Rust work in progress.

**Goal:** A dirty 50-row Netflix CSV, loaded once into Postgres, plus 7 cleaning tasks that each fill their own columns of a clean table, safe to run twice and in any order.

**Architecture:** `raw_titles` holds the CSV as text and is never changed. Each task reads raw columns, cleans them with pure pandas functions (`clean.py`, D65), and upserts only its own columns of `titles` (or its own table, `title_genres`) in one transaction (`tasks.py`). The Rust server doesn't change.

**Tech Stack:** Python 3.12, `pandas` (>=2.2), `psycopg` 3 (`psycopg[binary]`), `unittest`, PostgreSQL 16 (local socket), Make.

**Spec:** `docs/superpowers/specs/2026-12-11-netflix-cleaning-design.md` (D56 to D59, D61 to D64).

## Global Constraints

- Nothing in `src/` changes.
- Python code lives in `worker/`; the venv is `.venv/` (gitignored); the only packages are `psycopg[binary]>=3.1` and `pandas>=2.2` (D65).
- Connection: `psycopg.connect(conninfo, autocommit=True)`, where conninfo is `dbname=<name>` if a name is given, else `$DATABASE_URL`, else `dbname=netflix`. **Autocommit is required:** on a non-autocommit connection `conn.transaction()` only makes a savepoint and nothing is committed.
- Every task body runs inside one `with conn.transaction():` (D62).
- A task reads only `raw_titles` and writes only the columns it owns (D61):
  `fill_nulls` → title, director, rating; `normalize_type` → type; `normalize_countries` → country;
  `parse_dates` → date_added; `fix_release_year` → release_year; `parse_duration` → duration_minutes, seasons;
  `split_genres` → `title_genres`.
- Reading: `cursor.fetchall()` into `pd.DataFrame(rows, columns=...)`, never `pd.read_sql` (pandas warns on a psycopg connection). `show_id` is the index.
- Writing: before the insert, `NaN`/`NaT`/`pd.NA` become `None` (`df.astype(object).where(df.notna(), None)`), so they are stored as NULL.
- Cleaning functions take a `pd.Series` and return a `pd.Series` of the same length and index, never a Python loop over rows, never an exception (D65).
- Writes: `INSERT INTO titles (show_id, <cols>) VALUES (...) ON CONFLICT (show_id) DO UPDATE SET <col> = EXCLUDED.<col>, ...`.
- Values that can't be fixed: NULL in INT/DATE columns, `Unknown` in TEXT columns; never an exception (D64).
- "Blank" means `None`, empty or spaces only, or (case-insensitive, trimmed) `n/a`, `null`, `none`.
- Tests: `.venv/bin/python -m unittest discover -s worker -v`. Database tests use the database `netflix_test`, never `netflix`.
- Modules in `worker/` import each other by bare name (`from clean import clean_country`), because tests and scripts run with `worker/` on `sys.path`.

## Review Focus

1. **A country spelling not in the lookup** (`south korea`, `JAPAN`) is title-cased (`South Korea`, `Japan`), not turned into `Unknown`. Tested in Task 3.
2. **An impossible date** (`February 30, 2021`) becomes `None` instead of raising. Tested in Task 3.
3. **The same genre twice in one row** (`Dramas, Dramas`) gives one `title_genres` row, and an empty piece (`Dramas, , Comedies`) is dropped. Tested in Task 3.
4. **`split_genres` running first, on an empty `titles`**, must still work despite the foreign key: it creates the bare `titles` rows. Tested in Task 4.
5. **A task run before `make db-load`** (empty `raw_titles`) returns 0 and writes nothing, and `run_task.py` says to run `make db-load`. Tested in Task 4.

---

### Task 1 (step 39): the dirty CSV

**Files:**
- Create: `data/netflix_titles.csv`, `worker/test_csv.py`
- Modify: `docs/todo.md` (add Part 7 with steps 39 to 42 and point "Now:" at step 39)

**Interfaces:**
- Produces: `data/netflix_titles.csv` with header
  `show_id,type,title,director,country,date_added,release_year,rating,duration,listed_in`, rows `s1` to `s50`.

- [ ] **Step 1: Write the failing test** `worker/test_csv.py` (reads with `csv.DictReader`, path relative to this file: `Path(__file__).parent.parent / "data" / "netflix_titles.csv"`)

```python
class CsvShape(unittest.TestCase):
    def test_header(self):           # exactly the 10 columns above, in that order
    def test_fifty_rows_with_ids(self):  # [r["show_id"] for r in rows] == [f"s{i}" for i in range(1, 51)]
    def test_one_country_per_row(self):  # no "," in any country value
    def test_every_kind_of_dirt_appears(self):
        # For each (column, regex) below, at least one row's value fully matches (re.fullmatch).
        DIRT = {
            "type": [r"Movie", r"movie", r"MOVIE", r"TV Show", r"tv show", r"TV"],
            "title": [r"\s+\S.*", r".*\S\s+"],
            "director": [r"", r"N/A", r"null"],
            "country": [r"US", r"USA", r"usA", r"U\.S\.", r"United States", r"UK", r"U\.K\.",
                        r"United Kingdom", r"india", r"IND", r""],
            "date_added": [r"[A-Z][a-z]+ \d{1,2}, \d{4}", r"\d{4}-\d{2}-\d{2}", r"\d{2}/\d{2}/\d{4}", r""],
            "release_year": [r"\d{4}", r" \d{4} ", r"\d{4}\.0", r"'\d{4}", r"unknown", r""],
            "rating": [r"PG-13", r"pg-13", r"", r"N/A"],
            "duration": [r"\d+ min", r"\d+min", r"\d+ MIN", r"1 Season", r"[2-9] Seasons", r""],
            "listed_in": [r"[^,]+, [^,]+.*", r".*\S ,.*"],
        }
```

- [ ] **Step 2: Run it to make sure it fails**

Run: `python3 -m unittest discover -s worker -v`
Expected: FAIL / ERROR, `netflix_titles.csv` doesn't exist.

- [ ] **Step 3: Write `data/netflix_titles.csv` by hand**

50 real Netflix titles (a mix of movies and TV shows) with their real director, country, year,
rating, duration and genres, written messily so every pattern in `DIRT` appears at least once.
Every row has one country only. No field contains a newline. Quote fields that contain a comma
(`"September 25, 2021"`, `"Dramas, International Movies"`). Leave most values clean, so the
cleaned table looks like real data.

- [ ] **Step 4: Run the tests and make sure they pass**

Run: `python3 -m unittest discover -s worker -v`
Expected: 4 tests, OK.

- [ ] **Step 5: Add Part 7 to `docs/todo.md`, then commit**

Part 7 "The Netflix cleaning demo (D56 to D64)", with a link to this plan and steps 39 to 42 as the task titles. Tick 39.

```bash
git add data/netflix_titles.csv worker/test_csv.py docs/todo.md
git commit -m "feat: a dirty 50-row Netflix CSV for the worker to clean (D56)"
```

---

### Task 2 (step 40): tables and the one-time loader

**Prerequisite (the user runs it, once):** `sudo -u postgres createuser --createdb vntrxz`.

**Files:**
- Create: `worker/requirements.txt`, `sql/schema.sql`, `worker/db.py`, `worker/load_raw.py`, `worker/test_load.py`
- Modify: `.gitignore` (add `.venv/` and `__pycache__/`), `Makefile` (new targets, and add them to `.PHONY`)

**Interfaces:**
- Consumes: `data/netflix_titles.csv` (Task 1).
- Produces:
  ```python
  # db.py
  def connect(dbname: str | None = None) -> psycopg.Connection   # autocommit=True, see Global Constraints
  def create_tables(conn) -> None    # runs sql/schema.sql (all CREATE TABLE IF NOT EXISTS)
  def reset_clean(conn) -> None      # TRUNCATE titles, title_genres  (raw_titles untouched)
  CSV_PATH: Path                     # <repo>/data/netflix_titles.csv
  # load_raw.py
  def load_raw(conn, csv_path: Path = CSV_PATH) -> int   # rows now in raw_titles
  ```
  `sql/schema.sql` is the three tables exactly as in the spec ("Tables").

- [ ] **Step 1: Set up the venv and databases**

`worker/requirements.txt`: `psycopg[binary]>=3.1` and `pandas>=2.2`. Makefile targets:
- `venv`: `python3 -m venv .venv && .venv/bin/pip install -r worker/requirements.txt`
- `db-setup`: `createdb netflix` and `createdb netflix_test`, each `|| true` so re-running is fine
- `db-load`: `.venv/bin/python worker/load_raw.py`

Run: `make venv db-setup`
Expected: `psql -d netflix -c 'select 1'` prints one row.

- [ ] **Step 2: Write the failing tests** `worker/test_load.py` (`setUp`: `connect("netflix_test")`, `create_tables`; `tearDown`: close)

```python
def test_loads_fifty_rows(self):        # load_raw(conn) == 50; SELECT count(*) FROM raw_titles == 50
def test_loading_twice_still_fifty(self):  # load_raw twice → count == 50 (D63: safe to repeat)
def test_raw_values_kept_as_is(self):   # a row whose CSV country is "usA" has country == "usA" in raw_titles;
                                        # a row with an unquoted empty director has director IS NULL
def test_reset_clean_keeps_raw(self):   # insert ('s1') into titles, reset_clean → titles empty, raw still 50
```

- [ ] **Step 3: Run them to make sure they fail**

Run: `.venv/bin/python -m unittest discover -s worker -v`
Expected: the 4 CSV tests pass; `test_load` errors with `No module named 'db'`.

- [ ] **Step 4: Write `sql/schema.sql`, `db.py` and `load_raw.py`**

`load_raw`: inside one `conn.transaction()`: `create_tables`, `TRUNCATE raw_titles`, then
`cur.copy("COPY raw_titles FROM STDIN (FORMAT csv, HEADER true)")` and `copy.write(...)` with the
file opened **in binary mode** (psycopg's COPY accepts `str` only for `FORMAT text`). Return the row count.
`python3 worker/load_raw.py` prints `loaded 50 rows into raw_titles`.

- [ ] **Step 5: Run the tests and make sure they pass**

Run: `.venv/bin/python -m unittest discover -s worker -v`
Expected: 8 tests, OK. Then `make db-load` prints `loaded 50 rows into raw_titles`.

- [ ] **Step 6: Commit**

```bash
git add .gitignore Makefile sql/schema.sql worker/requirements.txt worker/db.py worker/load_raw.py worker/test_load.py docs/todo.md
git commit -m "feat: Postgres tables and a loader that copies the CSV into raw_titles (D57, D63)"
```

---

### Task 3 (step 41): the cleaning rules, as pure pandas functions

**Files:**
- Create: `worker/clean.py`, `worker/test_clean.py`

**Interfaces:**
- Produces (no database, no I/O; every function takes a column and returns a result of the same length and index):
  ```python
  import pandas as pd
  def blank_mask(s: pd.Series) -> pd.Series                  # bool: NaN/None, empty, spaces only, or n/a, null, none (any case)
  def clean_title(s: pd.Series) -> pd.Series                 # trimmed; blank → "Unknown"
  def clean_director(s: pd.Series) -> pd.Series              # trimmed; blank → "Unknown"
  def clean_rating(s: pd.Series) -> pd.Series                # trimmed, upper case; blank → "Not Rated"
  def clean_type(s: pd.Series) -> pd.Series                  # "Movie" | "TV Show" | "Unknown"
  def clean_country(s: pd.Series) -> pd.Series
  def clean_date(s: pd.Series) -> pd.Series                  # datetime64, NaT when it can't be read
  def clean_year(s: pd.Series) -> pd.Series                  # nullable Int64, <NA> when it can't be read
  def clean_duration(s: pd.Series) -> pd.DataFrame           # columns duration_minutes, seasons (both Int64)
  def clean_genres(s: pd.Series) -> pd.DataFrame             # columns show_id, genre: one row per genre; s is indexed by show_id
  COUNTRY_ALIASES: dict[str, str]   # key: lower case, dots removed, trimmed
  ```

- [ ] **Step 1: Write the failing tests** `worker/test_clean.py` (`unittest`; each case list is wrapped in `pd.Series(...)`, and the result is compared with `.tolist()`; `<NA>`/`NaT` are checked with `pd.isna`; one test method per function)

```python
blank_mask: [None, "", "   ", "N/A", "n/a", "null", "NULL", "none"] → all True;  ["Nolan", "0"] → both False
clean_title([" Stranger Things ", ""]) == ["Stranger Things", "Unknown"]
clean_director([None, "N/A", "null"]) == ["Unknown"] * 3;  clean_director([" Bong Joon Ho "]) == ["Bong Joon Ho"]
clean_rating(["pg-13", "TV-MA", "", "N/A"]) == ["PG-13", "TV-MA", "Not Rated", "Not Rated"]
clean_type(["Movie", "movie", "MOVIE", "TV Show", "tv show", "TV", None, "documentary"])
    == ["Movie"] * 3 + ["TV Show"] * 3 + ["Unknown"] * 2
clean_country: ["US", "USA", "usA", "U.S.", "United States", " us "] → all "United States"
               ["UK", "U.K.", "United Kingdom"] → all "United Kingdom";  ["india", "IND", "India"] → all "India"
               ["", None] → both "Unknown";  ["south korea", "JAPAN"] → ["South Korea", "Japan"]
clean_date: ["September 25, 2021", "2021-09-25", "09/25/2021", " 2021-09-25 "] → all datetime.date(2021, 9, 25)  (.dt.date)
            ["", None, "February 30, 2021", "yesterday"] → all NaT      # 03/04/2021 is March 4 (D65)
clean_year: ["2019", " 2019 ", "2019.0", "'2019"] → all 2019;  ["unknown", "", None, "2019.5"] → all <NA>
clean_duration(["90 min", "90min", "90 MIN", "1 Season", "3 Seasons", "", None, "ninety min"]):
    duration_minutes == [90, 90, 90, NA, NA, NA, NA, NA];  seasons == [NA, NA, NA, 1, 3, NA, NA, NA]
clean_genres(pd.Series(["Dramas, International Movies", "TV Dramas,TV Horror", "Dramas, Dramas", "Dramas, , Comedies", "", None],
                       index=["s1", "s2", "s3", "s4", "s5", "s6"])):
    rows [("s1","Dramas"), ("s1","International Movies"), ("s2","TV Dramas"), ("s2","TV Horror"),
          ("s3","Dramas"), ("s4","Dramas"), ("s4","Comedies")]      # blank rows give nothing; a space before the comma is trimmed
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `.venv/bin/python -m unittest discover -s worker -v`
Expected: ERROR, `No module named 'clean'`.

- [ ] **Step 3: Write `worker/clean.py`** (vectorised: no `for` loop over rows, no `apply` with a Python function per value)

`.str` methods already turn `None` into `NaN`, so the two behave the same. Build `blank_mask(s)` once (`s.isna() | s.str.strip().str.lower().isin(["", "n/a", "null", "none"])`).
- `clean_title`, `clean_director`, `clean_rating`: `s.str.strip()` (then `.str.upper()` for the rating), `.mask(blank, "Unknown" / "Not Rated")`.
- `clean_type`: `s.str.strip().str.lower().map({"movie": "Movie", "tv show": "TV Show", "tv": "TV Show"}).fillna("Unknown")`.
- `clean_country`: key = `s.str.strip().str.lower().str.replace(".", "", regex=False)`; `key.map(COUNTRY_ALIASES)`,
  then `.fillna(s.str.strip().str.title())` for a spelling not in the table, then `.mask(blank, "Unknown")`.
  `COUNTRY_ALIASES` covers at least `us`, `usa`, `united states`, `united states of america`, `uk`,
  `united kingdom`, `gb`, `great britain`, `india`, `ind`, plus any other messy spelling put in the CSV.
- `clean_date`: for the trimmed values, run `pd.to_datetime(v, format=f, errors="coerce")` once per format in
  `"%B %d, %Y"`, `"%Y-%m-%d"`, `"%m/%d/%Y"` and combine with `.fillna(...)` (first success wins). Not `format="mixed"` (D65).
- `clean_year`: `pd.to_numeric(s.str.strip().str.lstrip("'"), errors="coerce")`, keep only whole numbers
  (`.where(n % 1 == 0)`), then `.astype("Int64")`.
- `clean_duration`: `s.str.strip().str.extract(r"(?i)^(\d+)\s*(min|seasons?)$")` gives a number column and a unit column;
  minutes where the unit is `min`, seasons where it starts with `season`; both `pd.to_numeric(...).astype("Int64")`.
- `clean_genres`: `s.str.split(",")` → `.explode()` → `.str.strip()` → drop blank pieces → `reset_index()` renamed to
  `show_id`, `genre` → `drop_duplicates()` (keeps the first-seen order).

- [ ] **Step 4: Run the tests and make sure they pass**

Run: `.venv/bin/python -m unittest discover -s worker -v`
Expected: all OK (CSV, load, and the 10 new tests).

- [ ] **Step 5: Check the rules against the real CSV**

Run a one-off: `pd.read_csv("data/netflix_titles.csv", dtype=str, keep_default_na=False)`, then show the rows where
`clean_country` fell back to the title-cased spelling (not a value of `COUNTRY_ALIASES`), or where `clean_date`,
`clean_year` or `clean_duration` gave NaT/`<NA>` for a non-blank input. Expected: only the deliberate `unknown` year.
Anything else means the CSV has a spelling the rules miss: add it to the aliases or the tests.

- [ ] **Step 6: Commit**

```bash
git add worker/clean.py worker/test_clean.py docs/todo.md
git commit -m "feat: pandas cleaning rules for every Netflix column (D64, D65)"
```

---

### Task 4 (step 42): the 7 tasks, run by hand, proven safe to repeat in any order

**Files:**
- Create: `worker/tasks.py`, `worker/run_task.py`, `worker/test_tasks.py`, `docs/diagrams/06-cleaning-tasks.md`
- Modify: `Makefile` (new targets, `.PHONY`), `docs/todo.md`

**Interfaces:**
- Consumes: `connect`, `create_tables`, `reset_clean` (db.py), `load_raw` (load_raw.py), every `clean_*` (clean.py, pandas Series in and out).
- Produces (the worker loop in the next part calls only `run_task`):
  ```python
  def fill_nulls(conn) -> int            # each task returns the number of raw rows it handled
  def normalize_type(conn) -> int
  def normalize_countries(conn) -> int
  def parse_dates(conn) -> int
  def fix_release_year(conn) -> int
  def parse_duration(conn) -> int
  def split_genres(conn) -> int
  TASKS: dict[str, Callable]             # the 7 above, keyed by function name, in this order
  def run_task(conn, name: str) -> int   # unknown name → ValueError(f"unknown task: {name}")
  ```
  Two private helpers: `_read_raw(conn, *columns) -> pd.DataFrame` (indexed by `show_id`, `ORDER BY show_id`,
  built from `cursor.fetchall()`, never `pd.read_sql`) and `_upsert(conn, df: pd.DataFrame) -> None`
  (the statement in Global Constraints for the frame's columns, names through `psycopg.sql.Identifier`;
  `NaN`/`NaT`/`pd.NA` → `None`; rows through `executemany`).
  `split_genres` instead: `INSERT INTO titles (show_id) VALUES (%s) ON CONFLICT DO NOTHING` for each row, then
  `INSERT INTO title_genres (show_id, genre) VALUES (%s, %s) ON CONFLICT DO NOTHING` for each row of `clean_genres(...)`.

- [ ] **Step 1: Write the failing tests** `worker/test_tasks.py` (`setUp`: `connect("netflix_test")`, `load_raw`, `reset_clean`)

```python
def snapshot(conn):  # (SELECT * FROM titles ORDER BY show_id, SELECT * FROM title_genres ORDER BY show_id, genre)

def test_each_task_writes_only_its_columns(self):
    # for each name in TASKS: reset_clean, run_task(name); every titles column the task doesn't own
    # (see Global Constraints) is NULL in every row. Returns 50 each time.
def test_countries_are_normalized(self):
    # after normalize_countries: SELECT DISTINCT country contains none of "US", "USA", "usA", "U.S.", "UK", "IND", "india"
def test_split_genres_first_on_empty_titles(self):
    # reset_clean, split_genres → 50 titles rows exist (only show_id set), title_genres not empty   [Review Focus 4]
def test_twice_in_any_order_is_the_same(self):
    # D58: run every task once in TASKS order → expected = snapshot.
    # reset_clean; run the list (every name twice) shuffled with random.Random(7) → snapshot == expected.
    # reset_clean; same with random.Random(42) → snapshot == expected.
def test_empty_raw_does_nothing(self):
    # TRUNCATE raw_titles; run_task(conn, "fill_nulls") == 0; titles empty   [Review Focus 5]
def test_unknown_task(self):
    # assertRaises(ValueError) for run_task(conn, "drop_everything")
```

- [ ] **Step 2: Run them to make sure they fail**

Run: `.venv/bin/python -m unittest discover -s worker -v`
Expected: ERROR, `No module named 'tasks'`.

- [ ] **Step 3: Write `worker/tasks.py`**

Each task: `with conn.transaction():` → `_read_raw` → build the cleaned frame (`df["country"] = clean_country(df["country"])`
and so on) → `_upsert` (or the two genre inserts) → return `len(df)`. `parse_duration` writes both its columns from one
`clean_duration` call. `normalize_type` reads only `type`.

- [ ] **Step 4: Run the tests and make sure they pass**

Run: `.venv/bin/python -m unittest discover -s worker -v`
Expected: all OK.

- [ ] **Step 5: `run_task.py` and the Makefile shortcuts**

`worker/run_task.py <name>`: `connect()`, `run_task`, print `<name>: <n> rows`; if `n == 0`, also print
`raw_titles is empty: run make db-load first`; unknown name → print the error and the list of task names, exit 1.
Makefile:
- `task`: `.venv/bin/python worker/run_task.py $(NAME)`, with the usage message if `NAME` is missing, like `make job`
- `db-show`: `psql -d netflix -c 'SELECT * FROM titles ORDER BY length(show_id), show_id'`
  and the genre count per title
- `db-reset`: empty `titles` and `title_genres`
- `test-worker`: the unittest command above

Run by hand: `make db-load`, `make task NAME=normalize_countries`, `make db-show`.
Expected: `normalize_countries: 50 rows`, and `db-show` has only the country column filled.
Then run the other six in any order, and `db-show` shows a full, clean table.

- [ ] **Step 6: Diagram and todo**

`docs/diagrams/06-cleaning-tasks.md`: the CSV → `load_raw` → `raw_titles` (read only), then 7 arrows,
one per task, each into its own columns of `titles` / `title_genres`. Plain text, like diagrams 01 to 05.
Tick step 42 in `docs/todo.md`; "Now:" points at the worker loop (next part).

- [ ] **Step 7: Commit**

```bash
git add worker/tasks.py worker/run_task.py worker/test_tasks.py Makefile docs/diagrams/06-cleaning-tasks.md docs/todo.md
git commit -m "feat: seven cleaning tasks, each owning its columns, safe to repeat in any order (D58, D61, D62)"
```
