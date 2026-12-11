from db import CSV_PATH, connect, create_tables


def load_raw(conn, csv_path=CSV_PATH):
    """Empty raw_titles and copy the CSV in, as one transaction. Returns the rows now in the table.
    Safe to run twice: the second run starts by emptying the table (D63)."""
    with conn.transaction():
        create_tables(conn)
        conn.execute("TRUNCATE raw_titles")
        with conn.cursor() as cur:
            with cur.copy("COPY raw_titles FROM STDIN (FORMAT csv, HEADER true)") as copy:
                # binary mode: psycopg's COPY takes str only for FORMAT text
                with open(csv_path, "rb") as f:
                    while chunk := f.read(8192):
                        copy.write(chunk)
        return conn.execute("SELECT count(*) FROM raw_titles").fetchone()[0]


if __name__ == "__main__":
    with connect() as conn:
        print(f"loaded {load_raw(conn)} rows into raw_titles")
