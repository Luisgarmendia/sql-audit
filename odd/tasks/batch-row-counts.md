# Real row counts, linked to the query that produced them
For the version after 0.1.43.

## Specs
- **S1 Option per database**: an administrator turns on "registrar filas y duración" for chosen databases. Off by default. The generated script adds `BATCH_COMPLETED_GROUP` to that database's audit specification only. The screen says what it costs: one event per batch, the full text including literal values, and only sessions whose current database is that one.
- **S2 Link**: a batch event and the access events of the same query are shown together. From a SELECT: "la consulta completa devolvió N filas en M ms", with a link to it. From the batch: the tables it touched, in order.
- **S3 No guessing**: events are linked only by a rule proven on a live server. When it is ambiguous, the console says it could not be determined and never shows someone else's numbers.
- **S4 One number, one meaning**: totals belong to the whole batch, never repeated per table as if they were per table.
- **S5 Existing alerts**: the config and linked templates must not fire on batch text that only mentions their keywords. Mass read appears once a database sends counts, with the tables involved.

## Log
- L1 User, with a screenshot of a SELECT showing 0 rows: "mira eso de filas afectadas y filas devueltas no me sale en ninguna consulta"
- L2 Finding (live, SQL Server 2022): access events always carry 0; BATCH_COMPLETED carries the real counts and works in a database audit specification.
- L3 User: "ok pero para el Batch_complete ejecute deberia de estar ligado a la misma secion o ventana o secuencia o algo asi"
- L4 Live evidence (SQL Server 2022, 446 access events): `sequence_number` and `sequence_group_id` do not link events. Same `connection_id`, next batch in file order, and access time >= batch end - duration - 10 ms linked 444 of 446 and correctly rejected the other 2. Residual risk: a batch from another database followed within milliseconds by one in the audited database on the same connection.
- L5 The agent does not collect `connection_id`; the default categories do not include `admin` (BATCH_COMPLETED) nor `dml` (RPC_COMPLETED, data access). Adding the group to an existing specification did not take effect at once in the test: find out why before shipping a script.
