package factory

import (
	"errors"
	"fmt"
	"hash/fnv"
	"strings"
)

// maxServiceSuffixLen bounds the per-instance suffix used in service/unit
// names and install directories.
const maxServiceSuffixLen = 32

// serviceSuffixHashLen is the "-" plus the 8 hex digits appended when an
// instance id cannot be used verbatim.
const serviceSuffixHashLen = 9

// ServiceSuffix derives the per-instance suffix of the agent service name
// (`SqlAuditAgent$<suffix>`, `sqlaudit-agent-<suffix>`) and install directory
// from an instance id. It is deterministic and uses only [a-z0-9_-].
//
// An id that is already lowercase-safe and at most maxServiceSuffixLen long is
// used as is. Anything else (uppercase, dots, other characters, too long) is
// lowercased, stripped to the safe charset, truncated, and followed by "-" and
// the FNV-1a 32-bit hash (8 hex digits) of the ORIGINAL id, so two ids never
// collapse into one suffix even though Windows service names and paths are
// case-insensitive. The Rust agent implements the same rule
// (agent/crates/agent-bin/src/instance_suffix.rs); both are checked against
// testdata/service_suffix_cases.tsv.
func ServiceSuffix(instanceID string) (string, error) {
	if instanceID == "" {
		return "", errors.New("instance id must not be empty")
	}
	if len(instanceID) <= maxServiceSuffixLen && strings.IndexFunc(instanceID, notSuffixSafe) < 0 {
		return instanceID, nil
	}
	var b strings.Builder
	for _, r := range instanceID {
		if b.Len() == maxServiceSuffixLen-serviceSuffixHashLen {
			break
		}
		switch {
		case r >= 'A' && r <= 'Z':
			b.WriteRune(r + ('a' - 'A'))
		case notSuffixSafe(r):
			b.WriteByte('_')
		default:
			b.WriteRune(r)
		}
	}
	h := fnv.New32a()
	_, _ = h.Write([]byte(instanceID))
	return fmt.Sprintf("%s-%08x", b.String(), h.Sum32()), nil
}

func notSuffixSafe(r rune) bool {
	return !((r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') || r == '_' || r == '-')
}

// Names of the single shared installation older bundles created. They are
// only ever touched when their agent.conf carries the same instance id.
const (
	legacyWindowsServiceName = "SqlAuditAgent"
	legacyWindowsInstallDir  = "SQLAuditAgent" // under %ProgramFiles%
	legacyLinuxServiceName   = "sqlaudit-agent"
	legacyLinuxInstallDir    = "/opt/sqlaudit-agent"
	windowsServicePrefix     = "SqlAuditAgent$"
	linuxServicePrefix       = "sqlaudit-agent-"
	windowsInstallRoot       = `SQL Audit Platform\agent` // under %ProgramFiles%
	linuxInstallRoot         = "/opt/sql-audit-platform/agent"
)
