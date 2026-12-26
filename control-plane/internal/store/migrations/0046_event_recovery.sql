-- Event recovery (S3): audit_events rows skipped by pre-0.1.43 agents.
-- Additive: existing rows keep recovered = 0 and gain a canonical source_key.
-- source_key is either
--   p:<lowercase hex UTF-8 file_name>:<offset>:<sequence_number>
-- from raw (file_name non-empty; offset and sequence_number JSON integers or
-- digit-only strings of 1..18 digits, normalized without leading zeros), or
--   c:<token>|<token>|...
-- from the stable content columns in this order:
--   occurred_at, instance_id, database_name, engine, category, action,
--   principal, client_host, object_name, success, severity, session_id,
--   application_name, statement
-- where NULL is 'n', a text value is 'x' + lowercase hex UTF-8 bytes, and
-- success is '0'/'1'. The Go builder in event_source_key.go matches this SQL.
ALTER TABLE audit_events ADD COLUMN recovered INTEGER NOT NULL DEFAULT 0;
ALTER TABLE audit_events ADD COLUMN source_key TEXT;

UPDATE audit_events SET source_key = CASE
    WHEN (
        CASE WHEN json_valid(raw) THEN (
            json_type(raw, '$.file_name') = 'text'
            AND CAST(json_extract(raw, '$.file_name') AS TEXT) <> ''
            AND (
                (json_type(raw, '$.audit_file_offset') = 'integer'
                    AND json_extract(raw, '$.audit_file_offset') BETWEEN 0 AND 999999999999999999)
                OR (json_type(raw, '$.audit_file_offset') = 'text'
                    AND length(CAST(json_extract(raw, '$.audit_file_offset') AS TEXT)) BETWEEN 1 AND 18
                    AND CAST(json_extract(raw, '$.audit_file_offset') AS TEXT) NOT GLOB '*[^0-9]*')
            )
            AND (
                (json_type(raw, '$.sequence_number') = 'integer'
                    AND json_extract(raw, '$.sequence_number') BETWEEN 0 AND 999999999999999999)
                OR (json_type(raw, '$.sequence_number') = 'text'
                    AND length(CAST(json_extract(raw, '$.sequence_number') AS TEXT)) BETWEEN 1 AND 18
                    AND CAST(json_extract(raw, '$.sequence_number') AS TEXT) NOT GLOB '*[^0-9]*')
            )
        ) ELSE 0 END
    ) THEN
        'p:' || lower(hex(CAST(json_extract(raw, '$.file_name') AS BLOB))) || ':' ||
        CAST(CAST(json_extract(raw, '$.audit_file_offset') AS INTEGER) AS TEXT) || ':' ||
        CAST(CAST(json_extract(raw, '$.sequence_number') AS INTEGER) AS TEXT)
    ELSE
        'c:' ||
        CASE WHEN occurred_at IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(occurred_at AS BLOB))) END || '|' ||
        CASE WHEN instance_id IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(instance_id AS BLOB))) END || '|' ||
        CASE WHEN database_name IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(database_name AS BLOB))) END || '|' ||
        CASE WHEN engine IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(engine AS BLOB))) END || '|' ||
        CASE WHEN category IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(category AS BLOB))) END || '|' ||
        CASE WHEN action IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(action AS BLOB))) END || '|' ||
        CASE WHEN principal IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(principal AS BLOB))) END || '|' ||
        CASE WHEN client_host IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(client_host AS BLOB))) END || '|' ||
        CASE WHEN object_name IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(object_name AS BLOB))) END || '|' ||
        CAST(success AS TEXT) || '|' ||
        CASE WHEN severity IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(severity AS BLOB))) END || '|' ||
        CASE WHEN session_id IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(session_id AS BLOB))) END || '|' ||
        CASE WHEN application_name IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(application_name AS BLOB))) END || '|' ||
        CASE WHEN statement IS NULL THEN 'n' ELSE 'x' || lower(hex(CAST(statement AS BLOB))) END
    END;

CREATE INDEX idx_audit_events_instance_source_key ON audit_events (instance_id, source_key);
