-- Soft delete: "Delete meeting" hides a note instead of dropping it (and its
-- transcript, notes, action items and audio). See store/recovery.rs.
ALTER TABLE notes ADD COLUMN deleted_at INTEGER;
CREATE INDEX IF NOT EXISTS idx_notes_deleted ON notes(deleted_at);
