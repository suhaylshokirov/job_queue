import csv
import re
import unittest
from pathlib import Path

CSV_PATH = Path(__file__).parent.parent / "data" / "netflix_titles.csv"

HEADER = [
    "show_id", "type", "title", "director", "country",
    "date_added", "release_year", "rating", "duration", "listed_in",
]

# For each column: patterns that at least one row's value must match in full.
DIRT = {
    "type": [r"Movie", r"movie", r"MOVIE", r"TV Show", r"tv show", r"TV"],
    "title": [r"\s+\S.*", r".*\S\s+"],
    "director": [r"", r"N/A", r"null"],
    "country": [
        r"US", r"USA", r"usA", r"U\.S\.", r"United States", r"UK", r"U\.K\.",
        r"United Kingdom", r"india", r"IND", r"",
    ],
    "date_added": [
        r"[A-Z][a-z]+ \d{1,2}, \d{4}", r"\d{4}-\d{2}-\d{2}", r"\d{2}/\d{2}/\d{4}", r"",
    ],
    "release_year": [r"\d{4}", r" \d{4} ", r"\d{4}\.0", r"'\d{4}", r"unknown", r""],
    "rating": [r"PG-13", r"pg-13", r"", r"N/A"],
    "duration": [
        r"\d+ min", r"\d+min", r"\d+ MIN", r"1 Season", r"[2-9] Seasons", r"",
    ],
    "listed_in": [r"[^,]+, [^,]+.*", r".*\S ,.*"],
}


def read_rows():
    with open(CSV_PATH, newline="", encoding="utf-8") as f:
        return list(csv.DictReader(f))


class CsvShape(unittest.TestCase):
    def test_header(self):
        with open(CSV_PATH, newline="", encoding="utf-8") as f:
            self.assertEqual(next(csv.reader(f)), HEADER)

    def test_fifty_rows_with_ids(self):
        ids = [r["show_id"] for r in read_rows()]
        self.assertEqual(ids, [f"s{i}" for i in range(1, 51)])

    def test_one_country_per_row(self):
        for row in read_rows():
            self.assertNotIn(",", row["country"], row["show_id"])

    def test_every_kind_of_dirt_appears(self):
        rows = read_rows()
        for column, patterns in DIRT.items():
            for pattern in patterns:
                found = any(re.fullmatch(pattern, r[column]) for r in rows)
                self.assertTrue(found, f"no {column} value matches {pattern!r}")


if __name__ == "__main__":
    unittest.main()
