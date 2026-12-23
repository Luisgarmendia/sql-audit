-- Orders that end without being carried out ('not_possible', 'cancelled') and
-- why an agent will not exit for a restart or an update. Additive only.
ALTER TABLE agents ADD COLUMN restart_blocker TEXT NOT NULL DEFAULT '';
ALTER TABLE agent_orders ADD COLUMN closed_state TEXT NOT NULL DEFAULT '';
ALTER TABLE agent_orders ADD COLUMN closed_at TEXT;
