---
title: Instances and certificates — data model
owner: TBD
sources:
  - control-plane/internal/store/migrations/0001_init.sql
  - control-plane/internal/store/migrations/0002_instances_factory.sql
  - control-plane/internal/store/migrations/0003_instance_agent_config.sql
  - control-plane/internal/store/migrations/0009_certificates.sql
  - control-plane/internal/store/migrations/0010_legacy_revoked.sql
  - control-plane/internal/store/instances.go
  - control-plane/internal/store/agents.go
  - control-plane/internal/store/certificates.go
  - control-plane/internal/store/renewal.go
  - control-plane/internal/store/store.go
verified: e66b5fc
status: current
---

# Data model

Three tables in the embedded SQLite database, defined by migrations 0001,
0002, 0003, 0009 and 0010 (applied at startup by `store.Open` →
`control-plane/internal/store/migrate.go`). All timestamps are `TEXT` in the
fixed-width UTC layout `2006-01-02T15:04:05.000000000Z`
(`control-plane/internal/store/store.go:16` `timeLayout`), so they sort
chronologically. Foreign keys are enforced (`foreign_keys(1)` in the DSN,
`store.Open`).

```mermaid
erDiagram
    INSTANCES ||--o{ AGENTS : "instance_id (FK)"
    INSTANCES |o..o{ ISSUED_CERTIFICATES : "identity (client certs, no FK)"
    INSTANCES {
        TEXT id PK
        TEXT name
        TEXT engine
        TEXT host
        INTEGER port
        TEXT environment
        TEXT sql_username
        BLOB sql_password_enc
        TEXT categories
        TEXT audit_path
        TEXT sql_auth
        TEXT created_at
        TEXT updated_at
        TEXT revoked_at
        TEXT revoked_reason
        TEXT legacy_revoked_at
    }
    AGENTS {
        TEXT id PK
        TEXT instance_id FK
        TEXT version
        TEXT cert_serial
        TEXT status
        TEXT last_seen_at
        TEXT created_at
    }
    ISSUED_CERTIFICATES {
        TEXT serial PK
        TEXT kind
        TEXT identity
        TEXT not_before
        TEXT not_after
        TEXT issued_at
        TEXT revoked_at
        TEXT revoked_reason
    }
```

`issued_certificates` has no foreign key: `identity` is the instance id only for
client certificates, and the comma-joined SANs for the server certificate
(`control-plane/internal/store/certificates.go:IssuedCert`). `agents.instance_id`
is a real foreign key, which is why the ingest path bootstraps a missing instance
row before inserting an agent (`store/agents.go:UpsertAgent`).

## Data dictionary

### `instances` (`store.InstanceRecord`)

| Field | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|
| `id` | TEXT PK | Instance id, also the agent certificate identity | 1–64 bytes, first char alnum, rest alnum `-` `_` `.` (`factory.validateID`) | `factory.Register` via `CreateInstance`; agent bootstrap (`UpsertAgent`, `TouchAgent`) |
| `name` | TEXT NOT NULL | Display name | Non-empty; defaults to `id` | `CreateInstance`, `SaveInstance` |
| `engine` | TEXT NOT NULL | Database engine | `sqlserver` (factory rejects others: `engine must be sqlserver, got %q`); `unknown` from the agent bootstrap | `CreateInstance`, `SaveInstance`; bootstrap |
| `host` | TEXT NOT NULL | SQL Server host | Non-empty (`host must not be empty`) | `CreateInstance`, `SaveInstance`; bootstrap writes `''` |
| `port` | INTEGER NOT NULL | SQL Server TCP port | 1–65535, default 1433 | `CreateInstance`, `SaveInstance`; bootstrap writes `0` |
| `created_at` | TEXT NOT NULL | Creation time | UTC timestamp | `CreateInstance` (or now when zero) |
| `environment` | TEXT NOT NULL DEFAULT `''` | Free-form environment label | Trimmed string | `CreateInstance`, `SaveInstance` |
| `sql_username` | TEXT NOT NULL DEFAULT `''` | SQL login for the agent | Cleared when `sql_auth` becomes `windows` | `CreateInstance`, `SaveInstance` |
| `sql_password_enc` | BLOB NULL | SQL password sealed with AES-256-GCM under the master key (`nonce ‖ ciphertext`, AAD `sqlaudit-sql-password-v1`) | NULL when no password | `factory.Register` / `Update` via `sealSecret`; nil when cleared |
| `categories` | TEXT NOT NULL DEFAULT `''` | CSV of collected categories | `login`, `permission`, `ddl`, `dml`, `admin`; deduplicated; default `login,permission,ddl` | `normalizeCategories` |
| `updated_at` | TEXT NOT NULL DEFAULT `''` | Last update | UTC timestamp | `CreateInstance` (from the record, set to now by `factory.Register`) and `SaveInstance` |
| `audit_path` | TEXT NOT NULL DEFAULT `''` | SQL Server audit file pattern | ≤ 260 bytes, no control characters or quotes; when non-empty it must contain `*` or end with `.sqlaudit` | `CreateInstance`, `SaveInstance` |
| `sql_auth` | TEXT NOT NULL DEFAULT `sql` | SQL Server authentication mode | `windows` or `sql`; empty is stored as `sql` (`sqlAuthOrDefault`) | `CreateInstance`, `SaveInstance` |
| `revoked_at` | TEXT NULL | Set while the instance's agent certificates are revoked | UTC timestamp; cleared when a new client certificate is recorded | `store.RevokeInstance`; cleared by `store.RecordCertificate`; read by `GetInstance`, `ListInstances`, `ListAgents`. `SaveInstance` never writes it |
| `revoked_reason` | TEXT NULL | Admin-supplied reason, ≤ 200 runes | Free text | `RevokeInstance`; cleared with `revoked_at` |
| `legacy_revoked_at` | TEXT NULL | Sticky revocation of pre-registry certificates | UTC timestamp, never cleared | `RevokeInstance`; backfilled by migration 0010 from `revoked_at`. Not in `InstanceRecord` |

Note: the agent bootstrap (`UpsertAgent`, `TouchAgent`) inserts only
`id`, `name`, `engine`, `host`, `port` and `created_at`; the other columns take
their DDL defaults.

### `agents` (`store.Agent`)

| Field | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|
| `id` | TEXT PK | Agent id: the certificate identity, or the claimed instance id in `--insecure` mode (`ingest.agentID`) | The identity the CA validated (`ca.validateIdentity`: ≤ 64 bytes, no control characters, no `/` `?` `#` `%`, no surrounding whitespace) | `UpsertAgent`, `TouchAgent` |
| `instance_id` | TEXT NOT NULL REFERENCES `instances (id)` | Owning instance | Existing instance id (bootstrapped first) | `UpsertAgent`, `TouchAgent` |
| `version` | TEXT NOT NULL DEFAULT `''` | Agent version reported by `Heartbeat` | Free text, e.g. the crate version | `UpsertAgent` only; `TouchAgent` keeps it |
| `cert_serial` | TEXT NOT NULL DEFAULT `''` | Declared as the agent's certificate serial | Never written by any code; the registry keys on identity instead | nobody (see [states](states.md#findings)) |
| `status` | TEXT NOT NULL DEFAULT `offline` | Last reported status | Code only ever writes `online` (`AgentStatusOnline`) | `UpsertAgent`, `TouchAgent` |
| `last_seen_at` | TEXT NULL | Last heartbeat or accepted event batch | UTC timestamp | `UpsertAgent`, `TouchAgent` (throttled by `touchInterval` in `ReportEvents`) |
| `created_at` | TEXT NOT NULL | Creation time | UTC timestamp | `UpsertAgent`, `TouchAgent` |

`store.Agent.RevokedAt` is not a column of `agents`: `ListAgents` fills it from
`instances.revoked_at` through a `LEFT JOIN` (`control-plane/internal/store/query.go:ListAgents`).

### `issued_certificates` (`store.IssuedCert`)

| Field | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|
| `serial` | TEXT PK | Certificate serial | Lowercase hex of the X.509 serial (`ca.SerialHex`) | `RecordCertificate`, `RecordRenewedClientCert` |
| `kind` | TEXT NOT NULL | What the certificate is for | `client` or `server` (`store.CertKindClient`, `CertKindServer`) | same |
| `identity` | TEXT NOT NULL | Who it identifies | Instance id for client certificates; comma-joined SANs for the server certificate | same |
| `not_before` | TEXT NOT NULL | Validity start, from the encoded certificate | UTC timestamp (5 minutes in the past at issuance) | same |
| `not_after` | TEXT NOT NULL | Validity end | UTC timestamp: 90 days for client, 1 year for server | same |
| `issued_at` | TEXT NOT NULL | Issuance time | UTC timestamp | same |
| `revoked_at` | TEXT NULL | Revocation time | UTC timestamp | `RevokeInstance` only |
| `revoked_reason` | TEXT NULL | Revocation reason | Free text from the revoke request | `RevokeInstance` only |

Indexes: `idx_agents_instance_id` on `agents (instance_id)` (0001) and
`idx_issued_certificates_identity` on `issued_certificates (identity, issued_at)`
(0009), which serves `ListCertificates` and the renewal rate-limit count.

## Secrets and classification

`instances.sql_password_enc` is ciphertext, never plaintext; the master key that
opens it is outside these tables. The certificate registry holds public
certificate metadata only (no key material). The full classification is in
[data classification](../../security/data-classification.md).

## Retention

No code deletes rows from `instances`, `agents` or `issued_certificates` (no
`DELETE` statement exists for them in `control-plane/internal/store`). Revoked
certificates stay forever, and `legacy_revoked_at` is never cleared by design
(migration 0010). Database backup and retention of the whole file are owned by
[storage and retention](../storage-and-retention/README.md).

## Open questions

- Is `agents.cert_serial` meant to be populated? It is dead in the current code.
  `TBD (owner: control-plane maintainer)`.
- `instances` rows created by the agent bootstrap carry `engine = 'unknown'`,
  `host = ''` and `port = 0`. Such a row cannot be repaired through the API:
  `POST /api/instances` with the same id answers 409 `instance already exists`
  (`store.ErrInstanceExists`), and `PATCH` re-validates the merged record, so
  `validateInput` rejects the stored `engine` with
  `engine must be sqlserver, got "unknown"`. Whether the bootstrap should stay
  is `TBD (owner: control-plane maintainer)`.
