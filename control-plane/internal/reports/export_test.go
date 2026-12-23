package reports

import (
	"bytes"
	"encoding/csv"
	"strings"
	"testing"
	"unicode/utf8"
)

func TestWriteCSVSections(t *testing.T) {
	sections := []Section{
		{Name: "Resumen", Header: []string{"Métrica", "Valor"}, Rows: [][]string{
			{"Total", "1000000"},
			{"Comentario", `di "hola", adiós`},
			{"Línea", "a\nb"},
		}},
		{Name: "Por categoría", Header: []string{"Categoría", "Eventos"}},
	}
	var buf bytes.Buffer
	if err := WriteCSV(&buf, sections); err != nil {
		t.Fatalf("WriteCSV: %v", err)
	}
	out := buf.String()
	if !utf8.ValidString(out) {
		t.Fatal("CSV is not valid UTF-8")
	}
	if strings.HasPrefix(out, "\ufeff") {
		t.Fatal("CSV must not start with a BOM")
	}
	if strings.Contains(out, "1,000,000") {
		t.Fatalf("numbers must not be grouped: %q", out)
	}
	// RFC 4180 quoting: comma, quote and newline force quotes, quotes double
	// and a field newline becomes CRLF like every record terminator.
	for _, want := range []string{`"di ""hola"", adiós"`, "\"a\r\nb\""} {
		if !strings.Contains(out, want) {
			t.Fatalf("CSV %q does not contain %q", out, want)
		}
	}
	// Sections are separated by a blank line and introduced by "# <name>".
	if !strings.Contains(out, "\r\n\r\n# Por categoría\r\n") {
		t.Fatalf("CSV %q has no blank-line section separator", out)
	}
	if !strings.HasPrefix(out, "# Resumen\r\n") {
		t.Fatalf("CSV %q does not start with the first section header", out)
	}

	r := csv.NewReader(strings.NewReader(out))
	r.FieldsPerRecord = -1
	records, err := r.ReadAll()
	if err != nil {
		t.Fatalf("CSV does not parse: %v\n%s", err, out)
	}
	want := [][]string{
		{"# Resumen"},
		{"Métrica", "Valor"},
		{"Total", "1000000"},
		{"Comentario", `di "hola", adiós`},
		{"Línea", "a\nb"},
		{"# Por categoría"},
		{"Categoría", "Eventos"},
	}
	if len(records) != len(want) {
		t.Fatalf("records = %d, want %d\n%q", len(records), len(want), out)
	}
	for i := range want {
		if strings.Join(records[i], "|") != strings.Join(want[i], "|") {
			t.Fatalf("record %d = %q, want %q", i, records[i], want[i])
		}
	}
}

func TestWriteCSVEmpty(t *testing.T) {
	var buf bytes.Buffer
	if err := WriteCSV(&buf, nil); err != nil {
		t.Fatalf("WriteCSV: %v", err)
	}
	if buf.Len() != 0 {
		t.Fatalf("empty CSV = %q, want nothing", buf.String())
	}
}

func TestIntAndPercent(t *testing.T) {
	if got := Int(1234567); got != "1234567" {
		t.Fatalf("Int = %q, want 1234567", got)
	}
	if got := Percent(nil); got != "n/a" {
		t.Fatalf("Percent(nil) = %q, want n/a", got)
	}
	v := 12.5
	if got := Percent(&v); got != "12.5%" {
		t.Fatalf("Percent = %q, want 12.5%%", got)
	}
}

func TestWriteCSVNeutralisesFormulas(t *testing.T) {
	for in, want := range map[string]string{
		"=1+1": "'=1+1", "+cmd": "'+cmd", "-cmd": "'-cmd", "@SUM(A1)": "'@SUM(A1)",
		"\tx": "'\tx", "\rx": "'x", "-5.9%": "-5.9%", "+12%": "+12%", "-3": "-3", "+4.5": "+4.5",
		"-5.9%x": "'-5.9%x", "-": "'-", "a=b": "a=b", "": "",
	} {
		var buf bytes.Buffer
		if err := WriteCSV(&buf, []Section{{Name: "s", Rows: [][]string{{in, "z"}}}}); err != nil {
			t.Fatal(err)
		}
		got := buf.String()
		got = got[len("# s\r\n") : len(got)-len(",z\r\n")]
		if len(got) >= 2 && got[0] == '"' {
			got = got[1 : len(got)-1]
		}
		if got != want {
			t.Errorf("cell %q written as %q, want %q", in, got, want)
		}
	}
}
