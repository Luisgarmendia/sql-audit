package reports

import (
	"testing"
	"time"
)

func TestSpanishLabels(t *testing.T) {
	tests := []struct {
		name     string
		f        func(string) string
		in, want string
	}{
		{"login", CategoryLabel, "login", "Inicio de sesión"},
		{"ddl", CategoryLabel, "ddl", "DDL"},
		{"dml", CategoryLabel, "dml", "DML"},
		{"permission", CategoryLabel, "permission", "Permisos"},
		{"admin", CategoryLabel, "admin", "Administración"},
		{"unknown category", CategoryLabel, "other", "other"},
		{"brute", PresetLabel, "brute_force_success", "Éxito tras fuerza bruta"},
		{"off hours", PresetLabel, "off_hours_permission_change", "Cambio de permisos fuera de horario"},
		{"non dba", PresetLabel, "ddl_by_non_dba", "DDL de no DBA"},
		{"sensitive", PresetLabel, "first_access_sensitive", "Primer acceso a dato sensible"},
		{"xp", PresetLabel, "xp_cmdshell_use", "Uso de xp_cmdshell"},
		{"unknown preset", PresetLabel, "nope", "nope"},
		{"reviewed", DecisionLabel, "revisado", "Revisado"},
		{"justified", DecisionLabel, "justificado", "Justificado"},
		{"action", DecisionLabel, "requiere_accion", "Requiere acción"},
		{"unknown decision", DecisionLabel, "x", "x"},
		{"one failure", ReasonLabel, "1 failed login(s) within 5 minutes before", "1 inicio de sesión fallido en los 5 minutos anteriores"},
		{"failures", ReasonLabel, "4 failed login(s) within 5 minutes before", "4 inicios de sesión fallidos en los 5 minutos anteriores"},
		{"off hours reason", ReasonLabel, "Sat 23:15 America/Tegucigalpa outside Mon-Fri 08:00-18:00", "sáb 23:15, fuera del horario lun-vie 08:00-18:00"},
		{"ddl reason", ReasonLabel, "DDL by non-DBA principal", "DDL de un usuario no DBA"},
		{"table reason", ReasonLabel, "first access to sensitive table dbo.Pagos", "Primer acceso a la tabla sensible dbo.Pagos"},
		{"statement reason", ReasonLabel, "xp_cmdshell referenced in statement", "La sentencia menciona xp_cmdshell"},
		{"action reason", ReasonLabel, "xp_cmdshell action", "Acción xp_cmdshell"},
		{"unknown reason", ReasonLabel, "something else", "something else"},
	}
	for _, tt := range tests {
		if got := tt.f(tt.in); got != tt.want {
			t.Errorf("%s: %q = %q, want %q", tt.name, tt.in, got, tt.want)
		}
	}
}

func TestGrouped(t *testing.T) {
	for in, want := range map[int64]string{0: "0", 999: "999", 1000: "1,000", 1234567: "1,234,567", -12345: "-12,345"} {
		if got := Grouped(in); got != want {
			t.Errorf("Grouped(%d) = %q, want %q", in, got, want)
		}
	}
}

func TestLocalDates(t *testing.T) {
	ny, _, err := Location("America/New_York")
	if err != nil {
		t.Fatal(err)
	}
	at := time.Date(2026, 12, 23, 17, 9, 57, 123456789, time.UTC)
	if got := DateTime(at, ny); got != "2026-12-23 12:09:57" {
		t.Errorf("DateTime = %q", got)
	}
	for utc, want := range map[int]string{
		4: "2026-11-01 00:00:00",
		5: "2026-11-01 01:00:00 (UTC-04:00)",
		6: "2026-11-01 01:00:00 (UTC-05:00)",
		7: "2026-11-01 02:00:00",
	} {
		if got := HourLabel(time.Date(2026, 11, 1, utc, 0, 0, 0, time.UTC), ny); got != want {
			t.Errorf("HourLabel(%02d UTC) = %q, want %q", utc, got, want)
		}
	}
}

func TestDefaultZone(t *testing.T) {
	loc, name, err := Location("")
	if err != nil || name != "America/Tegucigalpa" || loc.String() != name {
		t.Fatalf("Location(\"\") = %v, %q, %v", loc, name, err)
	}
}
