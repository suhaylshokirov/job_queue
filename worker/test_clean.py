import datetime
import unittest

import pandas as pd

from clean import (
    blank_mask, clean_title, clean_director, clean_rating, clean_type,
    clean_country, clean_date, clean_year, clean_duration, clean_genres,
)


def S(values, **kw):
    return pd.Series(values, dtype=object, **kw)


class CleanTest(unittest.TestCase):
    def test_blank_mask(self):
        blanks = S([None, "", "   ", "N/A", "n/a", "null", "NULL", "none"])
        self.assertTrue(blank_mask(blanks).all())
        self.assertFalse(blank_mask(S(["Nolan", "0"])).any())

    def test_clean_title(self):
        self.assertEqual(clean_title(S([" Stranger Things ", ""])).tolist(),
                         ["Stranger Things", "Unknown"])

    def test_clean_director(self):
        self.assertEqual(clean_director(S([None, "N/A", "null"])).tolist(), ["Unknown"] * 3)
        self.assertEqual(clean_director(S([" Bong Joon Ho "])).tolist(), ["Bong Joon Ho"])

    def test_clean_rating(self):
        self.assertEqual(clean_rating(S(["pg-13", "TV-MA", "", "N/A"])).tolist(),
                         ["PG-13", "TV-MA", "Not Rated", "Not Rated"])

    def test_clean_type(self):
        got = clean_type(S(["Movie", "movie", "MOVIE", "TV Show", "tv show", "TV", None, "documentary"]))
        self.assertEqual(got.tolist(), ["Movie"] * 3 + ["TV Show"] * 3 + ["Unknown"] * 2)

    def test_clean_country(self):
        us = ["US", "USA", "usA", "U.S.", "United States", " us "]
        self.assertEqual(clean_country(S(us)).tolist(), ["United States"] * len(us))
        uk = ["UK", "U.K.", "United Kingdom"]
        self.assertEqual(clean_country(S(uk)).tolist(), ["United Kingdom"] * 3)
        india = ["india", "IND", "India"]
        self.assertEqual(clean_country(S(india)).tolist(), ["India"] * 3)
        self.assertEqual(clean_country(S(["", None])).tolist(), ["Unknown"] * 2)
        # a spelling not in the lookup is title-cased, not turned into Unknown
        self.assertEqual(clean_country(S(["south korea", "JAPAN"])).tolist(),
                         ["South Korea", "Japan"])

    def test_clean_date(self):
        good = clean_date(S(["September 25, 2021", "2021-09-25", "09/25/2021", " 2021-09-25 "]))
        self.assertEqual(good.dt.date.tolist(), [datetime.date(2021, 9, 25)] * 4)
        bad = clean_date(S(["", None, "February 30, 2021", "yesterday"]))
        self.assertTrue(pd.isna(bad).all())
        # month first (D65): 03/04/2021 is March 4
        self.assertEqual(clean_date(S(["03/04/2021"])).dt.date.tolist(), [datetime.date(2021, 3, 4)])

    def test_clean_year(self):
        good = clean_year(S(["2019", " 2019 ", "2019.0", "'2019"]))
        self.assertEqual(good.tolist(), [2019] * 4)
        bad = clean_year(S(["unknown", "", None, "2019.5"]))
        self.assertTrue(pd.isna(bad).all())
        self.assertEqual(str(good.dtype), "Int64")

    def test_clean_duration(self):
        got = clean_duration(S(["90 min", "90min", "90 MIN", "1 Season", "3 Seasons", "", None, "ninety min"]))
        self.assertEqual(list(got.columns), ["duration_minutes", "seasons"])
        minutes = [90, 90, 90] + [None] * 5
        seasons = [None] * 3 + [1, 3] + [None] * 3
        self.assertEqual([None if pd.isna(v) else int(v) for v in got["duration_minutes"]], minutes)
        self.assertEqual([None if pd.isna(v) else int(v) for v in got["seasons"]], seasons)

    def test_clean_genres(self):
        s = S(["Dramas, International Movies", "TV Dramas,TV Horror", "Dramas, Dramas",
               "Dramas, , Comedies", "", None],
              index=["s1", "s2", "s3", "s4", "s5", "s6"])
        got = clean_genres(s)
        self.assertEqual(list(got.columns), ["show_id", "genre"])
        self.assertEqual(list(got.itertuples(index=False, name=None)), [
            ("s1", "Dramas"), ("s1", "International Movies"),
            ("s2", "TV Dramas"), ("s2", "TV Horror"),
            ("s3", "Dramas"), ("s4", "Dramas"), ("s4", "Comedies"),
        ])


if __name__ == "__main__":
    unittest.main()
