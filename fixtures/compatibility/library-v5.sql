-- Generated from a disposable FeedLizard 1.0.0 library after importing
-- library.opml and atom.xml, reading and starring Second story.
-- Use logical FTS rows so SQLite builds its own internal index.
PRAGMA foreign_keys = ON;
BEGIN;
CREATE TABLE folders (
    id INTEGER PRIMARY KEY,
    stable_id TEXT NOT NULL UNIQUE CHECK(length(stable_id) BETWEEN 1 AND 200),
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 500),
    parent_id INTEGER REFERENCES folders(id) ON DELETE SET NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    modified_at INTEGER NOT NULL,
    UNIQUE(parent_id, name COLLATE NOCASE)
);
INSERT INTO folders VALUES (1, 'folder:v1:0000000000000001', 'News & Analysis', NULL, 0, 1798318624, 1798318624);
INSERT INTO folders VALUES (2, 'folder:v1:0000000000000002', 'Technology', 1, 0, 1798318624, 1798318624);
CREATE TABLE feeds (
    stable_id TEXT PRIMARY KEY CHECK(length(stable_id) BETWEEN 1 AND 200),
    normalized_url TEXT NOT NULL UNIQUE CHECK(length(normalized_url) BETWEEN 1 AND 4096),
    fetch_url TEXT NOT NULL CHECK(length(fetch_url) BETWEEN 1 AND 4096),
    site_url TEXT,
    display_name TEXT NOT NULL CHECK(length(display_name) BETWEEN 1 AND 1000),
    publisher_name TEXT NOT NULL CHECK(length(publisher_name) BETWEEN 1 AND 1000),
    custom_name TEXT,
    description TEXT,
    format TEXT NOT NULL CHECK(format IN ('rss', 'atom', 'json')),
    folder_id INTEGER REFERENCES folders(id) ON DELETE SET NULL,
    favicon_url TEXT,
    icon_candidates TEXT,
    feed_image_url TEXT,
    etag TEXT,
    last_modified TEXT,
    last_refresh_at INTEGER,
    last_refresh_status TEXT,
    created_at INTEGER NOT NULL,
    modified_at INTEGER NOT NULL
, last_refresh_attempt_at INTEGER, last_http_status INTEGER, consecutive_failures INTEGER NOT NULL DEFAULT 0, last_refresh_error TEXT, effective_fetch_url TEXT);
INSERT INTO feeds VALUES ('feed:v1:c550f13a25b17b26fcdce9c39c9490ac5d66953e75b94abbea0413637e3ac4ff', 'https://www.bleepingcomputer.com/feed', 'https://www.bleepingcomputer.com/feed/', 'https://www.bleepingcomputer.com/', 'BleepingComputer', 'BleepingComputer', NULL, NULL, 'rss', 2, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 1798318624, 1798318624, NULL, NULL, 0, NULL, NULL);
INSERT INTO feeds VALUES ('feed:v1:0733e9d2254c349970eb0b99d22356fc233fbe388645e577a0288ecb5c98fd3c', 'https://example.com/atom.xml', 'https://example.com/atom.xml', NULL, 'Atom Café', 'Atom Café', NULL, NULL, 'atom', 2, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 1798318624, 1798318624, NULL, NULL, 0, NULL, NULL);
INSERT INTO feeds VALUES ('feed:v1:46b82d1d624892c74bdf4fac5a7d0b1c897ee5a2b04759889305424b50687320', 'https://json.example/feed.json', 'https://json.example/feed.json', NULL, 'JSON Feed', 'JSON Feed', NULL, NULL, 'json', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 1798318624, 1798318624, NULL, NULL, 0, NULL, NULL);
INSERT INTO feeds VALUES ('feed:v1:082e3e7042580db8b157e64edbc7367b247e80d762ac0960cbc6d115154b38d9', 'https://example.net/feed.xml', 'https://example.net/feed.xml', 'https://example.net/', 'Example Atom', 'Example Atom', NULL, NULL, 'atom', NULL, NULL, NULL, NULL, NULL, NULL, 1798318624, 'success', 1798318624, 1798318624, NULL, NULL, 0, NULL, NULL);
CREATE TABLE articles (
    stable_id TEXT PRIMARY KEY CHECK(length(stable_id) BETWEEN 1 AND 200),
    feed_stable_id TEXT NOT NULL REFERENCES feeds(stable_id) ON DELETE CASCADE,
    provider_id TEXT,
    url TEXT,
    title TEXT NOT NULL CHECK(length(title) BETWEEN 1 AND 4000),
    author TEXT,
    summary TEXT,
    content TEXT,
    published_at INTEGER,
    updated_at INTEGER,
    inserted_at INTEGER NOT NULL,
    image_url TEXT,
    image_source TEXT,
    enclosure_url TEXT,
    enclosure_type TEXT,
    is_read INTEGER NOT NULL DEFAULT 0 CHECK(is_read IN (0, 1)),
    is_starred INTEGER NOT NULL DEFAULT 0 CHECK(is_starred IN (0, 1)),
    retention_at INTEGER NOT NULL,
    modified_at INTEGER NOT NULL
);
INSERT INTO articles VALUES ('article:v1:c4e0c9ed998b9e00b7e13c89984c78c6f6d9f6a251bcda348e614c55fce0f218', 'feed:v1:082e3e7042580db8b157e64edbc7367b247e80d762ac0960cbc6d115154b38d9', 'urn:uuid:story-2', 'https://example.net/second', 'Second story', 'Grace Hopper', NULL, NULL, 1787662800, NULL, 1798318624, NULL, NULL, NULL, NULL, 1, 1, 1787662800, 1798318625);
CREATE TABLE folder_sequence (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    last_id INTEGER NOT NULL CHECK(last_id >= 0)
);
INSERT INTO folder_sequence VALUES (1, 2);
CREATE TABLE reading_positions (
    article_id TEXT NOT NULL REFERENCES articles(stable_id) ON DELETE CASCADE,
    full_text INTEGER NOT NULL CHECK(full_text IN (0, 1)),
    progress REAL NOT NULL CHECK(progress BETWEEN 0 AND 1),
    paged INTEGER NOT NULL CHECK(paged IN (0, 1)),
    anchor INTEGER CHECK(anchor >= 0),
    PRIMARY KEY(article_id, full_text)
) WITHOUT ROWID;
CREATE VIRTUAL TABLE article_fts USING fts5(
    article_id UNINDEXED,
    title,
    summary,
    content,
    feed_name,
    tokenize = 'unicode61 remove_diacritics 2'
);
INSERT INTO article_fts VALUES ('article:v1:c4e0c9ed998b9e00b7e13c89984c78c6f6d9f6a251bcda348e614c55fce0f218', 'Second story', NULL, NULL, 'Example Atom');
-- Add a known page anchor to exercise restoration across schema changes.
INSERT INTO reading_positions SELECT stable_id, 0, 0.375, 1, 12 FROM articles;
CREATE INDEX feeds_folder_idx ON feeds(folder_id, display_name, stable_id);
CREATE INDEX articles_retention_idx ON articles(is_starred, retention_at, stable_id);
CREATE INDEX articles_feed_order_idx ON articles(feed_stable_id, COALESCE(published_at, updated_at, inserted_at) DESC, stable_id DESC);
CREATE INDEX articles_library_order_idx ON articles(COALESCE(published_at, updated_at, inserted_at) DESC, stable_id DESC);
CREATE INDEX articles_unread_order_idx ON articles(is_read, COALESCE(published_at, updated_at, inserted_at) DESC, stable_id DESC);
CREATE INDEX articles_starred_order_idx ON articles(is_starred, COALESCE(published_at, updated_at, inserted_at) DESC, stable_id DESC);
CREATE INDEX articles_unread_feed_idx ON articles(feed_stable_id) WHERE is_read=0;
PRAGMA user_version = 5;
COMMIT;
