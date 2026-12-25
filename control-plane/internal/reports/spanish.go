package reports

import (
	"regexp"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/i18n"
)

// Localized wording and formats of the PDF export. Spanish labels match the
// web console (web/src/lib/i18n.svelte.js); an unknown value prints as is.

type labelPair struct{ es, en string }

var categoryLabels = map[string]labelPair{
	"login": {es: "Inicio de sesión", en: "Login"}, "ddl": {es: "DDL", en: "DDL"}, "dml": {es: "DML", en: "DML"},
	"permission": {es: "Permisos", en: "Permissions"}, "admin": {es: "Administración", en: "Admin"},
}

var presetLabels = map[string]labelPair{
	"brute_force_success":         {es: "Éxito tras fuerza bruta", en: "Success after brute force"},
	"off_hours_permission_change": {es: "Cambio de permisos fuera de horario", en: "Off-hours permission change"},
	"ddl_by_non_dba":              {es: "DDL de no DBA", en: "DDL by non-DBA"},
	"first_access_sensitive":      {es: "Primer acceso a dato sensible", en: "First access to sensitive data"},
	"xp_cmdshell_use":             {es: "Uso de xp_cmdshell", en: "xp_cmdshell use"},
}

var decisionLabels = map[string]labelPair{
	"revisado": {es: "Revisado", en: "Reviewed"}, "justificado": {es: "Justificado", en: "Justified"},
	"requiere_accion": {es: "Requiere acción", en: "Needs action"},
}

var reasonLabels = map[string]labelPair{
	"DDL by non-DBA principal":            {es: "DDL de un usuario no DBA", en: "DDL by a non-DBA principal"},
	"xp_cmdshell referenced in statement": {es: "La sentencia menciona xp_cmdshell", en: "The statement references xp_cmdshell"},
	"xp_cmdshell action":                  {es: "Acción xp_cmdshell", en: "xp_cmdshell action"},
}

func label(labels map[string]labelPair, lang i18n.Lang, v string) string {
	if l, ok := labels[v]; ok {
		return i18n.Pick(lang, l.es, l.en)
	}
	return v
}

// CategoryLabel names an event category in Spanish.
func CategoryLabel(v string) string { return CategoryLabelLang(i18n.ES, v) }

// CategoryLabelLang names an event category in lang.
func CategoryLabelLang(lang i18n.Lang, v string) string { return label(categoryLabels, lang, v) }

// PresetLabel names a risk preset in Spanish.
func PresetLabel(v string) string { return PresetLabelLang(i18n.ES, v) }

// PresetLabelLang names a risk preset in lang.
func PresetLabelLang(lang i18n.Lang, v string) string { return label(presetLabels, lang, v) }

// DecisionLabel names a decision state in Spanish.
func DecisionLabel(v string) string { return DecisionLabelLang(i18n.ES, v) }

// DecisionLabelLang names a decision state in lang.
func DecisionLabelLang(lang i18n.Lang, v string) string { return label(decisionLabels, lang, v) }

// The risk reasons the store writes.
var (
	failedLoginsReason = regexp.MustCompile(`^(\d+) failed login\(s\) within 5 minutes before$`)
	offHoursReason     = regexp.MustCompile(`^(Mon|Tue|Wed|Thu|Fri|Sat|Sun) (\d\d:\d\d) \S+ outside Mon-Fri 08:00-18:00$`)
	weekdayLabels      = map[string]string{"Mon": "lun", "Tue": "mar", "Wed": "mié", "Thu": "jue", "Fri": "vie", "Sat": "sáb", "Sun": "dom"}
	weekdayLabelsEN    = map[string]string{"Mon": "Mon", "Tue": "Tue", "Wed": "Wed", "Thu": "Thu", "Fri": "Fri", "Sat": "Sat", "Sun": "Sun"}
)

// ReasonLabel translates the reason of a risk row in Spanish. The zone of an
// off-hours reason is dropped: the document header states it.
func ReasonLabel(v string) string { return ReasonLabelLang(i18n.ES, v) }

// ReasonLabelLang translates the reason of a risk row in lang. The zone of an
// off-hours reason is dropped: the document header states it.
func ReasonLabelLang(lang i18n.Lang, v string) string {
	if m := failedLoginsReason.FindStringSubmatch(v); m != nil {
		if lang == i18n.EN {
			if m[1] == "1" {
				return "1 failed login in the previous 5 minutes"
			}
			return m[1] + " failed logins in the previous 5 minutes"
		}
		if m[1] == "1" {
			return "1 inicio de sesión fallido en los 5 minutos anteriores"
		}
		return m[1] + " inicios de sesión fallidos en los 5 minutos anteriores"
	}
	if m := offHoursReason.FindStringSubmatch(v); m != nil {
		if lang == i18n.EN {
			return weekdayLabelsEN[m[1]] + " " + m[2] + ", outside Mon-Fri 08:00-18:00"
		}
		return weekdayLabels[m[1]] + " " + m[2] + ", fuera del horario lun-vie 08:00-18:00"
	}
	if table, ok := strings.CutPrefix(v, "first access to sensitive table "); ok {
		return i18n.Pick(lang,
			"Primer acceso a la tabla sensible "+table,
			"First access to sensitive table "+table)
	}
	return label(reasonLabels, lang, v)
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
