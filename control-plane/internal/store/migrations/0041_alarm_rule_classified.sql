-- Classified access rule condition: nullable boolean (0/1); NULL means the
-- rule has no classified restriction. Additive, no existing row is rewritten.
ALTER TABLE alarm_rules ADD COLUMN classified INTEGER CHECK (classified IN (0, 1));
