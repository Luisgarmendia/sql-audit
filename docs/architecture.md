# Architecture

This document describes the proposed architecture of the centralized SQL audit platform. An agent written in Rust runs on each SQL server and ships audit events to a central control plane. The control plane is a self-contained, cross-platform desktop app (Wails, Go) that embeds storage, the alarm/rules engine, the UI, and an agent factory with an internal CA. Agents and the control plane communicate over mTLS on TCP (gRPC/HTTP2).

```mermaid
---
title: Arquitectura propuesta: auditoría SQL centralizada
---
flowchart LR
  subgraph g_servers["Servers SQL (N)"]
    n_sql[("Instancia SQL<br/><small>SQL Server / otro</small>")]
    n_agent["Agente<br/><small>Rust</small>"]
  end
  subgraph g_core["App de escritorio (plano de control, autosuficiente)"]
    n_ingest["Colector / Ingesta<br/><small>gRPC + mTLS</small>"]
    n_store[("Almacén embebido<br/><small>SQLite / DuckDB</small>")]
    n_rules("Motor de alarmas")
    n_api["UI de escritorio"]
    n_factory("Fábrica de agentes + CA")
  end
  subgraph g_out["Salidas"]
    n_notify>"Notificaciones"]
    n_admin(["Operador"])
  end
  n_sql ==>|"Expone logs de auditoría"| n_agent
  n_agent -.->|"Envía eventos (seguro, con buffer)"| n_ingest
  n_ingest ==>|"Persiste eventos"| n_store
  n_store ==>|"Alimenta evaluación de recurrencia"| n_rules
  n_rules -.->|"Dispara alarmas"| n_notify
  n_api -->|"Consulta vistas de auditoría"| n_store
  n_api -->|"Envía configuración de auditoría"| n_agent
  n_admin -->|"Opera y configura"| n_api
  n_factory --o|"Entrega agente pre-configurado + certificado"| n_agent
```

See `odd/tasks/sql-audit-platform.md` for the complete specs, ADRs and tasks.
