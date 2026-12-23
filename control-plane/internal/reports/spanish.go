package reports

import (
	"regexp"
	"strings"
	"time"
)

// Spanish wording and formats of the PDF export. Labels match the web console
// (web/src/lib/i18n.svelte.js); an unknown value prints as is.

var categoryLabels = map[string]string{
	"login": "Inicio de sesión", "ddl": "DDL", "dml": "DML",
	"permission": "Permisos", "admin": "Administración",
}

var presetLabels = map[string]string{
	"brute_force_success":         "Éxito tras fuerza bruta",
	"off_hours_permission_change": "Cambio de permisos fuera de horario",
	"ddl_by_non_dba":              "DDL de no DBA",
	"first_access_sensitive":      "Primer acceso a dato sensible",
	"xp_cmdshell_use":             "Uso de xp_cmdshell",
}

var decisionLabels = map[string]string{
	"revisado": "Revisado", "justificado": "Justificado", "requiere_accion": "Requiere acción",
}

func label(labels map[string]string, v string) string {
	if l, ok := labels[v]; ok {
		return l
	}
	return v
}

// CategoryLabel names an event category.
func CategoryLabel(v string) string { return label(categoryLabels, v) }

// PresetLabel names a risk preset.
func PresetLabel(v string) string { return label(presetLabels, v) }

// DecisionLabel names a decision state.
func DecisionLabel(v string) string { return label(decisionLabels, v) }

// The risk reasons the store writes.
var (
	failedLoginsReason = regexp.MustCompile(`^(\d+) failed login\(s\) within 5 minutes before$`)
	offHoursReason     = regexp.MustCompile(`^(Mon|Tue|Wed|Thu|Fri|Sat|Sun) (\d\d:\d\d) \S+ outside Mon-Fri 08:00-18:00$`)
	weekdayLabels      = map[string]string{"Mon": "lun", "Tue": "mar", "Wed": "mié", "Thu": "jue", "Fri": "vie", "Sat": "sáb", "Sun": "dom"}
)

// ReasonLabel translates the reason of a risk row. The zone of an off-hours
// reason is dropped: the document header states it.
func ReasonLabel(v string) string {
	if m := failedLoginsReason.FindStringSubmatch(v); m != nil {
		if m[1] == "1" {
			return "1 inicio de sesión fallido en los 5 minutos anteriores"
		}
		return m[1] + " inicios de sesión fallidos en los 5 minutos anteriores"
	}
	if m := offHoursReason.FindStringSubmatch(v); m != nil {
		return weekdayLabels[m[1]] + " " + m[2] + ", fuera del horario lun-vie 08:00-18:00"
	}
	if table, ok := strings.CutPrefix(v, "first access to sensitive table "); ok {
		return "Primer acceso a la tabla sensible " + table
	}
	return label(map[string]string{
		"DDL by non-DBA principal":            "DDL de un usuario no DBA",
		"xp_cmdshell referenced in statement": "La sentencia menciona xp_cmdshell",
		"xp_cmdshell action":                  "Acción xp_cmdshell",
	}, v)
}

// Grouped formats a count with thousands separators, as the web console does.
func Grouped(n int64) string {
	s := Int(n)
	for i := len(s) - 3; i > 0 && s[i-1] != '-'; i -= 3 {
		s = s[:i] + "," + s[i:]
	}
	return s
}

const dateTimeLayout = "2006-01-02 15:04:05"

// DateTime formats an instant as local date and time.
func DateTime(t time.Time, loc *time.Location) string {
	return t.In(loc).Format(dateTimeLayout)
}

// HourLabel is DateTime for an hour bucket. A local hour the zone repeats
// carries its UTC offset so both buckets stay distinct.
func HourLabel(t time.Time, loc *time.Location) string {
	local := t.In(loc)
	text := local.Format(dateTimeLayout)
	_, offset := local.Zone()
	for _, step := range []time.Duration{-24 * time.Hour, 24 * time.Hour} {
		_, other := local.Add(step).Zone()
		twin := local.Add(time.Duration(offset-other) * time.Second)
		if other != offset && twin.Format(dateTimeLayout) == text {
			return text + " (UTC" + local.Format("-07:00") + ")"
		}
	}
	return text
}
