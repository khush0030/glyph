-- Remembered voices (on-device speaker embeddings), one row per named person.
-- embedding = little-endian f32 mean of the L2-normalised per-recording
-- embeddings enrolled under this name; n = how many were averaged.
CREATE TABLE IF NOT EXISTS voices (
    name       TEXT PRIMARY KEY,
    embedding  BLOB NOT NULL,
    n          INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
