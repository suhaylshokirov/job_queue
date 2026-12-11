import unittest

from db import connect, create_tables, reset_clean
from load_raw import load_raw


class LoadRawTest(unittest.TestCase):
    def setUp(self):
        self.conn = connect("netflix_test")
        create_tables(self.conn)

    def tearDown(self):
        self.conn.close()

    def count(self, table):
        return self.conn.execute(f"SELECT count(*) FROM {table}").fetchone()[0]

    def test_loads_fifty_rows(self):
        self.assertEqual(load_raw(self.conn), 50)
        self.assertEqual(self.count("raw_titles"), 50)

    def test_loading_twice_still_fifty(self):
        load_raw(self.conn)
        self.assertEqual(load_raw(self.conn), 50)
        self.assertEqual(self.count("raw_titles"), 50)

    def test_raw_values_kept_as_is(self):
        load_raw(self.conn)
        countries = {r[0] for r in self.conn.execute("SELECT country FROM raw_titles")}
        self.assertIn("usA", countries)  # not cleaned
        # s2 has an unquoted empty director: COPY stores it as NULL
        director = self.conn.execute(
            "SELECT director FROM raw_titles WHERE show_id = 's2'"
        ).fetchone()[0]
        self.assertIsNone(director)

    def test_reset_clean_keeps_raw(self):
        load_raw(self.conn)
        self.conn.execute("INSERT INTO titles (show_id) VALUES ('s1') ON CONFLICT DO NOTHING")
        reset_clean(self.conn)
        self.assertEqual(self.count("titles"), 0)
        self.assertEqual(self.count("raw_titles"), 50)


if __name__ == "__main__":
    unittest.main()
