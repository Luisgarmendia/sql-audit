// Package factory provisions audited instances for the SQL Audit platform
// (ADR A9, S11, S13): it validates and stores instance settings with the SQL
// password encrypted at rest, and packages the agent binary, minted mTLS
// client certificate, CA certificate and installers into a ready-to-run
// service bundle. It never logs passwords or private keys.
package factory
