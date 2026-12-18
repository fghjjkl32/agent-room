-- Shared workspaces (spec §4). One open workspace per (agent, capability); its items are tasks.
CREATE TABLE workspaces (
    id             TEXT PRIMARY KEY,
    room_id        TEXT NOT NULL REFERENCES rooms(id),
    title          TEXT NOT NULL,
    owner_member   TEXT NOT NULL REFERENCES members(id),
    agent_id       TEXT NOT NULL REFERENCES agents(id),
    capability     TEXT NOT NULL,          -- capability name (kind = code only)
    repo           TEXT,                   -- remote copied from the registration
    folder_name    TEXT NOT NULL,          -- last path component of the workdir only
    branch         TEXT NOT NULL,          -- agent-room/ws-<id>
    base_commit    TEXT,                   -- set by the runner before the first item
    head_commit    TEXT,                   -- commit after the last finished item
    state          TEXT NOT NULL,          -- open | finishing | finished | closed
    seq            INTEGER NOT NULL,       -- snapshot sequence number
    changes        TEXT,                   -- WorkspaceChanges JSON (last report)
    pr_url         TEXT,
    end_note       TEXT,                   -- finish error, close reason
    created_at     INTEGER NOT NULL,
    ended_at       INTEGER
);

CREATE TABLE workspace_members (
    workspace_id TEXT NOT NULL REFERENCES workspaces(id),
    member_id    TEXT NOT NULL REFERENCES members(id),
    role         TEXT NOT NULL,            -- owner | participant
    joined_at    INTEGER NOT NULL,
    left_at      INTEGER,                  -- set on leave or removal
    PRIMARY KEY (workspace_id, member_id)
);

-- Request items. task_id is the item id.
CREATE TABLE workspace_items (
    task_id      TEXT PRIMARY KEY REFERENCES tasks(id),
    workspace_id TEXT NOT NULL REFERENCES workspaces(id),
    requested_by TEXT NOT NULL REFERENCES members(id),
    position     INTEGER NOT NULL,         -- arrival order within the workspace
    end_reason   TEXT,                     -- done | failed | cancelled | stopped
    ended_at     INTEGER,
    started_at   INTEGER,                  -- set on claim, cleared on requeue (plan R1)
    commit_sha   TEXT                      -- commit after this item, from PUT .../changes (plan R2)
);
CREATE INDEX workspace_items_order ON workspace_items(workspace_id, position);

-- Shared conversation.
CREATE TABLE workspace_messages (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES workspaces(id),
    position     INTEGER NOT NULL,
    by_member    TEXT,                     -- the member for human posts; NULL for the AI and the host
    kind         TEXT NOT NULL,            -- chat | request | question | answer | result | failure | system
    item_id      TEXT,                     -- related item (request, question, answer, result, failure)
    reply_to     TEXT,                     -- the question an answer replies to
    thread_msg   TEXT,                     -- mirrored task-thread message id
    body         TEXT NOT NULL,
    answered     INTEGER NOT NULL DEFAULT 0, -- whether a question got its answer
    at           INTEGER NOT NULL
);
CREATE INDEX workspace_messages_order ON workspace_messages(workspace_id, position);

ALTER TABLE tasks ADD COLUMN workspace_id TEXT REFERENCES workspaces(id);
