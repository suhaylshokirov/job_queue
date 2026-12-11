import random
import unittest

from db import connect, reset_clean
from load_raw import load_raw
from tasks import TASKS, run_task

TITLES_COLUMNS = ["type", "title", "director", "rating", "country",
                  "date_added", "release_year", "duration_minutes", "seasons"]

# which titles columns each task owns (D61); split_genres owns the title_genres table instead
OWNS = {
    "fill_nulls": ["title", "director", "rating"],
    "normalize_type": ["type"],
    "normalize_countries": ["country"],
    "parse_dates": ["date_added"],
    "fix_release_year": ["release_year"],
    "parse_duration": ["duration_minutes", "seasons"],
    "split_genres": [],
}


def snapshot(conn):
    titles = conn.execute("SELECT * FROM titles ORDER BY show_id").fetchall()
    genres = conn.execute("SELECT * FROM title_genres ORDER BY show_id, genre").fetchall()
    return titles, genres


class TasksTest(unittest.TestCase):
    def setUp(self):
        self.conn = connect("netflix_test")
        load_raw(self.conn)
        reset_clean(self.conn)

    def tearDown(self):
        self.conn.close()

    def test_each_task_writes_only_its_columns(self):
        for name in TASKS:
            with self.subTest(task=name):
                reset_clean(self.conn)
                self.assertEqual(run_task(self.conn, name), 50)
                for column in TITLES_COLUMNS:
                    if column in OWNS[name]:
                        continue
                    n = self.conn.execute(
                        f"SELECT count(*) FROM titles WHERE {column} IS NOT NULL").fetchone()[0]
                    self.assertEqual(n, 0, f"{name} wrote {column}")

    def test_countries_are_normalized(self):
        run_task(self.conn, "normalize_countries")
        countries = {r[0] for r in self.conn.execute("SELECT DISTINCT country FROM titles")}
        for messy in ["US", "USA", "usA", "U.S.", "UK", "U.K.", "IND", "india"]:
            self.assertNotIn(messy, countries)
        self.assertIn("United States", countries)

    def test_split_genres_first_on_empty_titles(self):
        run_task(self.conn, "split_genres")
        n_titles = self.conn.execute("SELECT count(*) FROM titles").fetchone()[0]
        n_genres = self.conn.execute("SELECT count(*) FROM title_genres").fetchone()[0]
        self.assertEqual(n_titles, 50)
        self.assertGreater(n_genres, 0)

    def test_twice_in_any_order_is_the_same(self):  # D58
        for name in TASKS:
            run_task(self.conn, name)
        expected = snapshot(self.conn)
        for seed in (7, 42):
            with self.subTest(seed=seed):
                reset_clean(self.conn)
                names = list(TASKS) * 2
                random.Random(seed).shuffle(names)
                for name in names:
                    run_task(self.conn, name)
                self.assertEqual(snapshot(self.conn), expected)

    def test_empty_raw_does_nothing(self):
        self.conn.execute("TRUNCATE raw_titles")
        self.assertEqual(run_task(self.conn, "fill_nulls"), 0)
        self.assertEqual(self.conn.execute("SELECT count(*) FROM titles").fetchone()[0], 0)

    def test_unknown_task(self):
        with self.assertRaises(ValueError):
            run_task(self.conn, "drop_everything")


if __name__ == "__main__":
    unittest.main()
