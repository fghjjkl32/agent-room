-- Poll token for a pending join request (stored hashed, like every secret).
ALTER TABLE members ADD COLUMN poll_hash TEXT NOT NULL DEFAULT '';
