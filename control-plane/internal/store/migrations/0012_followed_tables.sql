-- Tables followed for audit per database (S6). Actions are an uppercase,
-- sorted CSV subset of SELECT, INSERT, UPDATE, DELETE.
CREATE TABLE followed_tables (
    instance_id   TEXT NOT NULL,
    database_name TEXT NOT NULL,
    schema_name   TEXT NOT NULL,
    table_name    TEXT NOT NULL,
    actions       TEXT NOT NULL,
    label         TEXT NOT NULL DEFAULT '',
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    PRIMARY KEY (instance_id, database_name, schema_name, table_name)
);
