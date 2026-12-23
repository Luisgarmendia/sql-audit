package factory

import "slices"

// Names of the platform's audit objects, exported for drift detection.
const (
	// PlatformSpecPrefix starts the name of every platform audit specification.
	PlatformSpecPrefix = auditName
	// ServerSpecName is the platform's server audit specification.
	ServerSpecName = serverSpecName
)

// ServerGroups is what the platform's server audit specification should hold.
type ServerGroups struct {
	// Required groups must be present (sorted, no duplicates).
	Required []string
	// Allowed groups may be present: Required plus the version-gated
	// sensitivity group when the categories include it (sorted, no duplicates).
	// Any other group on the specification is extra.
	Allowed []string
}

// ExpectedServerGroups returns the server audit groups generated for a
// categories CSV (empty selects all). serverMajor is the SQL Server major
// version, 0 when unknown: the sensitivity group exists only on SQL Server 2019+
// (major 15), so it is required only when the version is known to be at least
// 15 and is merely allowed otherwise.
func ExpectedServerGroups(categories string, serverMajor int) ServerGroups {
	allowed := slices.Clone(groupsForCategories(categories))
	slices.Sort(allowed)
	allowed = slices.Compact(allowed)
	required := allowed
	if serverMajor < 15 {
		required = slices.DeleteFunc(slices.Clone(allowed), func(g string) bool { return g == sensitivityGroup })
	}
	return ServerGroups{Required: required, Allowed: allowed}
}
