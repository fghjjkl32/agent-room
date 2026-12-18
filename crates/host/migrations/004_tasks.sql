-- Attachments (artifact ids, JSON) and the final text of a finished task.
ALTER TABLE tasks ADD COLUMN attachments TEXT NOT NULL DEFAULT '[]';
ALTER TABLE tasks ADD COLUMN result TEXT;
