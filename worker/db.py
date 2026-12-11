import os
from pathlib import Path

import psycopg

ROOT = Path(__file__).resolve().parent.parent
CSV_PATH = ROOT / "data" / "netflix_titles.csv"
SCHEMA_PATH = ROOT / "sql" / "schema.sql"


def connect(dbname=None):
    """Open a connection. autocommit=True so that conn.transaction() really commits
    (on a normal connection it would only make a savepoint)."""
    if dbname is not None:
        conninfo = f"dbname={dbname}"
    else:
        conninfo = os.environ.get("DATABASE_URL", "dbname=netflix")
    return psycopg.connect(conninfo, autocommit=True)


def create_tables(conn):
    """Run sql/schema.sql: every statement is CREATE TABLE IF NOT EXISTS, so it is safe to repeat."""
    conn.execute(SCHEMA_PATH.read_text())


def reset_clean(conn):
    """Empty the clean tables. raw_titles is never touched (D61)."""
    conn.execute("TRUNCATE titles, title_genres")
