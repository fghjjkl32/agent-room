-- Fencing token of the current claim, and the state a paused thread returns to on resume.
ALTER TABLE tasks ADD COLUMN lease_id TEXT;
ALTER TABLE tasks ADD COLUMN paused_from TEXT;

-- What the claimer's AI did, appended in order.
CREATE TABLE worklog (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id TEXT NOT NULL REFERENCES tasks(id),
    at      INTEGER NOT NULL,
    kind    TEXT NOT NULL,
    text    TEXT NOT NULL
);
CREATE INDEX worklog_task ON worklog(task_id, id);
