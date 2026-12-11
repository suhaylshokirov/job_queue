"""The seven cleaning tasks (D58, D61, D62).

Every task has the same shape, all inside one transaction:
  read raw columns -> clean them with the pure functions in clean.py -> upsert only its own columns.
Because raw_titles never changes and no two tasks write the same column, running a task twice,
or the tasks in any order, always ends with the same tables."""
import pandas as pd
from psycopg import sql

from clean import (
    clean_country, clean_date, clean_director, clean_duration, clean_genres,
    clean_rating, clean_title, clean_type, clean_year,
)


def _read_raw(conn, *columns):
    """The raw columns, as a DataFrame indexed by show_id. fetchall() instead of pd.read_sql,
    which warns on a psycopg connection (D65)."""
    query = sql.SQL("SELECT show_id, {} FROM raw_titles ORDER BY show_id").format(
        sql.SQL(", ").join(sql.Identifier(c) for c in columns))
    rows = conn.execute(query).fetchall()
    return pd.DataFrame(rows, columns=["show_id", *columns]).set_index("show_id")


def _upsert(conn, df):
    """Insert each row of df into titles, or update just df's columns if show_id is already there."""
    columns = list(df.columns)
    query = sql.SQL(
        "INSERT INTO titles (show_id, {cols}) VALUES (%s, {marks}) "
        "ON CONFLICT (show_id) DO UPDATE SET {sets}"
    ).format(
        cols=sql.SQL(", ").join(sql.Identifier(c) for c in columns),
        marks=sql.SQL(", ").join(sql.Placeholder() for _ in columns),
        sets=sql.SQL(", ").join(
            sql.SQL("{c} = EXCLUDED.{c}").format(c=sql.Identifier(c)) for c in columns),
    )
    # NaN, NaT and <NA> become None, which is stored as NULL (D64)
    values = df.astype(object).where(df.notna(), None)
    rows = [(show_id, *row) for show_id, row in zip(values.index, values.itertuples(index=False))]
    with conn.cursor() as cur:
        cur.executemany(query, rows)


def _run(conn, columns, clean):
    """Read `columns`, let `clean(df)` turn them into the cleaned frame, upsert it."""
    with conn.transaction():
        raw = _read_raw(conn, *columns)
        if raw.empty:  # make db-load hasn't run: nothing to do
            return 0
        _upsert(conn, clean(raw))
        return len(raw)


def fill_nulls(conn):
    return _run(conn, ["title", "director", "rating"], lambda raw: pd.DataFrame({
        "title": clean_title(raw["title"]),
        "director": clean_director(raw["director"]),
        "rating": clean_rating(raw["rating"]),
    }))


def normalize_type(conn):
    return _run(conn, ["type"], lambda raw: pd.DataFrame({"type": clean_type(raw["type"])}))


def normalize_countries(conn):
    return _run(conn, ["country"],
                lambda raw: pd.DataFrame({"country": clean_country(raw["country"])}))


def parse_dates(conn):
    return _run(conn, ["date_added"],
                lambda raw: pd.DataFrame({"date_added": clean_date(raw["date_added"])}))


def fix_release_year(conn):
    return _run(conn, ["release_year"],
                lambda raw: pd.DataFrame({"release_year": clean_year(raw["release_year"])}))


def parse_duration(conn):
    return _run(conn, ["duration"], lambda raw: clean_duration(raw["duration"]))


def split_genres(conn):
    with conn.transaction():
        raw = _read_raw(conn, "listed_in")
        if raw.empty:
            return 0
        genres = clean_genres(raw["listed_in"])
        with conn.cursor() as cur:
            # title_genres points at titles, so the bare titles rows must exist first
            cur.executemany("INSERT INTO titles (show_id) VALUES (%s) ON CONFLICT DO NOTHING",
                            [(show_id,) for show_id in raw.index])
            cur.executemany(
                "INSERT INTO title_genres (show_id, genre) VALUES (%s, %s) ON CONFLICT DO NOTHING",
                list(genres.itertuples(index=False, name=None)))
        return len(raw)


TASKS = {f.__name__: f for f in (
    fill_nulls, normalize_type, normalize_countries, parse_dates,
    fix_release_year, parse_duration, split_genres,
)}


def run_task(conn, name):
    """Run one task by name; the worker loop will call only this."""
    if name not in TASKS:
        raise ValueError(f"unknown task: {name}")
    return TASKS[name](conn)
