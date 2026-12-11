"""The cleaning rules (D64, D65). Pure pandas: a column goes in, a cleaned column comes out.
No database, no files, no loops over rows, and nothing here raises on a bad value."""
import pandas as pd

BLANK_WORDS = ["", "n/a", "null", "none"]

# key: lower case, dots removed, trimmed. value: the one name we keep.
COUNTRY_ALIASES = {
    "us": "United States",
    "usa": "United States",
    "united states": "United States",
    "united states of america": "United States",
    "uk": "United Kingdom",
    "gb": "United Kingdom",
    "great britain": "United Kingdom",
    "united kingdom": "United Kingdom",
    "india": "India",
    "ind": "India",
}

DATE_FORMATS = ["%B %d, %Y", "%Y-%m-%d", "%m/%d/%Y"]  # the last one is month first


def _text(s):
    """The column as trimmed text. A missing value stays missing (<NA>)."""
    return s.astype("string").str.strip()


def blank_mask(s):
    """True where the value is missing, empty, spaces only, or n/a, null, none (any case)."""
    return (s.isna() | _text(s).str.lower().isin(BLANK_WORDS)).astype(bool)


def clean_title(s):
    return _text(s).mask(blank_mask(s), "Unknown")


def clean_director(s):
    return _text(s).mask(blank_mask(s), "Unknown")


def clean_rating(s):
    return _text(s).str.upper().mask(blank_mask(s), "Not Rated")


def clean_type(s):
    kinds = {"movie": "Movie", "tv show": "TV Show", "tv": "TV Show"}
    return _text(s).str.lower().map(kinds).fillna("Unknown")


def clean_country(s):
    text = _text(s)
    key = text.str.lower().str.replace(".", "", regex=False)
    known = key.map(COUNTRY_ALIASES)
    # a spelling we don't know is kept, just title-cased: "south korea" -> "South Korea"
    return known.fillna(text.str.title()).mask(blank_mask(s), "Unknown")


def clean_date(s):
    text = _text(s)
    result = pd.Series(pd.NaT, index=s.index, dtype="datetime64[ns]")
    for fmt in DATE_FORMATS:  # first format that reads the value wins
        result = result.fillna(pd.to_datetime(text, format=fmt, errors="coerce"))
    return result


def clean_year(s):
    n = pd.to_numeric(_text(s).str.lstrip("'"), errors="coerce")
    return n.where(n % 1 == 0).astype("Int64")  # 2019.5 is not a year


def clean_duration(s):
    parts = _text(s).str.extract(r"(?i)^(\d+)\s*(min|seasons?)$")
    number = pd.to_numeric(parts[0])
    unit = parts[1].str.lower()
    return pd.DataFrame({
        "duration_minutes": number.where(unit == "min").astype("Int64"),
        "seasons": number.where(unit.str.startswith("season", na=False)).astype("Int64"),
    })


def clean_genres(s):
    """s is indexed by show_id. Returns one row per (show_id, genre)."""
    pieces = s.astype("string").str.split(",").explode().str.strip()
    pieces = pieces[pieces.notna() & (pieces != "")]
    genres = pieces.rename_axis("show_id").reset_index(name="genre")
    return genres.drop_duplicates().reset_index(drop=True)
