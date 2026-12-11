-- The CSV as it is: every column TEXT, nothing cleaned. Never changed by a task (D61).
CREATE TABLE IF NOT EXISTS raw_titles (
    show_id TEXT, type TEXT, title TEXT, director TEXT, country TEXT,
    date_added TEXT, release_year TEXT, rating TEXT, duration TEXT, listed_in TEXT
);

-- The clean table. Each column has exactly one owner task; NULL = that task hasn't run yet.
CREATE TABLE IF NOT EXISTS titles (
    show_id          TEXT PRIMARY KEY,
    type             TEXT,   -- normalize_type
    title            TEXT,   -- fill_nulls
    director         TEXT,   -- fill_nulls
    rating           TEXT,   -- fill_nulls
    country          TEXT,   -- normalize_countries
    date_added       DATE,   -- parse_dates
    release_year     INT,    -- fix_release_year
    duration_minutes INT,    -- parse_duration
    seasons          INT     -- parse_duration
);

-- Owned by split_genres.
CREATE TABLE IF NOT EXISTS title_genres (
    show_id TEXT REFERENCES titles(show_id),
    genre   TEXT,
    PRIMARY KEY (show_id, genre)
);
