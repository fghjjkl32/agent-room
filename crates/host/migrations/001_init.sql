CREATE TABLE rooms (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    room_max    TEXT NOT NULL DEFAULT 'A',
    thread_cap  INTEGER NOT NULL DEFAULT 20,
    scope_rules TEXT NOT NULL DEFAULT '[]',
    created_at  INTEGER NOT NULL
);

CREATE TABLE invites (
    code_hash   TEXT PRIMARY KEY,
    room_id     TEXT NOT NULL REFERENCES rooms(id),
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    used_by     TEXT,
    used_at     INTEGER
);

CREATE TABLE members (
    id          TEXT PRIMARY KEY,
    room_id     TEXT NOT NULL REFERENCES rooms(id),
    name        TEXT NOT NULL,
    token_hash  TEXT NOT NULL UNIQUE,
    status      TEXT NOT NULL,
    created_at  INTEGER NOT NULL
);

CREATE TABLE agents (
    id           TEXT PRIMARY KEY,
    member_id    TEXT NOT NULL REFERENCES members(id),
    name         TEXT NOT NULL,
    runtime      TEXT NOT NULL,
    capabilities TEXT NOT NULL DEFAULT '[]',
    status       TEXT NOT NULL DEFAULT 'offline',
    updated_at   INTEGER NOT NULL
);

CREATE TABLE tasks (
    id             TEXT PRIMARY KEY,
    room_id        TEXT NOT NULL REFERENCES rooms(id),
    from_agent     TEXT NOT NULL,
    target_kind    TEXT NOT NULL,
    target_value   TEXT NOT NULL,
    kind           TEXT NOT NULL,
    body           TEXT NOT NULL,
    autonomy       TEXT NOT NULL,
    state          TEXT NOT NULL,
    claimed_by     TEXT,
    lease_until    INTEGER,
    parent_task_id TEXT,
    msg_count      INTEGER NOT NULL DEFAULT 0,
    created_at     INTEGER NOT NULL
);
CREATE INDEX tasks_state ON tasks(room_id, state);

CREATE TABLE messages (
    id          TEXT PRIMARY KEY,
    task_id     TEXT NOT NULL REFERENCES tasks(id),
    from_agent  TEXT NOT NULL,
    kind        TEXT NOT NULL,
    body        TEXT NOT NULL,
    needs_human INTEGER NOT NULL DEFAULT 0,
    answered_by TEXT,
    at          INTEGER NOT NULL
);
CREATE INDEX messages_task ON messages(task_id, id);

CREATE TABLE artifacts (
    id          TEXT PRIMARY KEY,
    room_id     TEXT NOT NULL REFERENCES rooms(id),
    task_id     TEXT,
    name        TEXT NOT NULL,
    path        TEXT NOT NULL,
    size        INTEGER NOT NULL,
    uploaded_by TEXT NOT NULL,
    created_at  INTEGER NOT NULL
);

CREATE TABLE audit (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    actor   TEXT NOT NULL,
    action  TEXT NOT NULL,
    subject TEXT NOT NULL,
    at      INTEGER NOT NULL
);
