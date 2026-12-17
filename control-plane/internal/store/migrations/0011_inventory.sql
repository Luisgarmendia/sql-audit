-- Table inventory snapshots reported by agents (S5). One snapshot per
-- instance + database replaces the previous rows in one transaction.
CREATE TABLE inventory_tables (
    instance_id   TEXT NOT NULL,
    database_name TEXT NOT NULL,
    schema_name   TEXT NOT NULL,
    table_name    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    PRIMARY KEY (instance_id, database_name, schema_name, table_name)
);

CREATE TABLE inventory_columns (
    instance_id                  TEXT NOT NULL,
    database_name                TEXT NOT NULL,
    schema_name                  TEXT NOT NULL,
    table_name                   TEXT NOT NULL,
    column_name                  TEXT NOT NULL,
    ordinal                      INTEGER NOT NULL,
    data_type                    TEXT NOT NULL,
    nullable                     INTEGER NOT NULL CHECK (nullable IN (0, 1)),
    is_computed                  INTEGER NOT NULL CHECK (is_computed IN (0, 1)),
    sensitivity_label            TEXT NOT NULL DEFAULT '',
    sensitivity_information_type TEXT NOT NULL DEFAULT '',
    sensitivity_rank             TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (instance_id, database_name, schema_name, table_name, column_name)
);
