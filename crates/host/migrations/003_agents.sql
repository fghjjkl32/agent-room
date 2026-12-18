-- `capabilities` holds what passed the room scope rules; `submitted_capabilities` keeps what the
-- member sent, so loosening the rules can re-admit capabilities. Presence is computed, not stored.
ALTER TABLE agents ADD COLUMN submitted_capabilities TEXT NOT NULL DEFAULT '[]';
CREATE UNIQUE INDEX agents_member_name ON agents(member_id, name);
