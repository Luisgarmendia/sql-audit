-- Management reports (S6): saved decisions on a report subject.
-- Additive: no existing table or row changes.
CREATE TABLE report_decisions (
    id         TEXT PRIMARY KEY,
    scope      TEXT NOT NULL CHECK (scope IN ('principal', 'instance', 'risk')),
    subject    TEXT NOT NULL CHECK (length(subject) > 0),
    range_from TEXT,
    range_to   TEXT,
    status     TEXT NOT NULL CHECK (status IN ('revisado', 'justificado', 'requiere_accion')),
    comment    TEXT NOT NULL DEFAULT '' CHECK (length(comment) <= 2000),
    author     TEXT NOT NULL,
    created_at TEXT NOT NULL
);

-- Latest decision per subject and filtered decision lists.
CREATE INDEX idx_report_decisions_subject ON report_decisions (scope, subject, created_at DESC);
CREATE INDEX idx_report_decisions_status ON report_decisions (status, created_at DESC);
