package factory

// writeWhereGuidance documents that the server-audit script never touches the
// audit WHERE predicate and how an operator restores their own after an
// earlier version wrote exclusion clauses there.
func (g *scriptGen) writeWhereGuidance() {
	audit := bracket(auditName)
	g.w("-- The audit WHERE predicate belongs to the operator. This script never creates,\n")
	g.w("-- replaces or removes it, and does not read or validate the Noise exclusions:\n")
	g.w("-- the agent alone applies every exclusion rule in its query within ~60 s.\n")
	g.w("-- Excluded events are still written to the .sqlaudit files.\n")
	g.w("-- If an earlier version wrote exclusion clauses into the audit filter, this\n")
	g.w("-- script leaves the current predicate untouched. Show it and restore your own:\n")
	g.w("--   SELECT predicate FROM sys.server_audits WHERE name = N'" + auditName + "';\n")
	g.w("--   ALTER SERVER AUDIT " + audit + " WITH (STATE = OFF);\n")
	g.w("--   ALTER SERVER AUDIT " + audit + " WHERE <su filtro>;\n")
	g.w("--   -- or remove any filter:\n")
	g.w("--   ALTER SERVER AUDIT " + audit + " REMOVE WHERE;\n")
	g.w("--   ALTER SERVER AUDIT " + audit + " WITH (STATE = ON);\n")
}
