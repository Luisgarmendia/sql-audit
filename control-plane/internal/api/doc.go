// Package api serves the read API and the embedded web UI for the control
// plane. The HTTP endpoint is loopback-only by construction (config rejects
// non-loopback listen addresses) and every request is Host-checked to defend
// against DNS rebinding.
package api
