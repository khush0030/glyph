-- Transcripts are English; segments.original_text keeps the words as spoken
-- (Hindi / Hinglish) so nothing is lost and "Show original" is possible.
ALTER TABLE segments ADD COLUMN original_text TEXT;
