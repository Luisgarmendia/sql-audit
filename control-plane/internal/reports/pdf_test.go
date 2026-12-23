package reports

import (
	"bytes"
	"fmt"
	"strconv"
	"strings"
	"testing"
)

// parsePDF validates the header, trailer, xref offsets and stream lengths of
// a generated PDF and returns its objects by number.
func parsePDF(t *testing.T, pdf []byte) map[int][]byte {
	t.Helper()
	if !bytes.HasPrefix(pdf, []byte("%PDF-1.4\n")) {
		t.Fatalf("PDF does not start with the 1.4 header: %q", pdf[:8])
	}
	if !bytes.HasSuffix(pdf, []byte("%%EOF\n")) {
		t.Fatalf("PDF does not end with %%%%EOF")
	}
	i := bytes.LastIndex(pdf, []byte("startxref\n"))
	if i < 0 {
		t.Fatal("PDF has no startxref")
	}
	rest := pdf[i+len("startxref\n"):]
	j := bytes.IndexByte(rest, '\n')
	if j < 0 {
		t.Fatal("startxref has no offset line")
	}
	off, err := strconv.Atoi(string(rest[:j]))
	if err != nil {
		t.Fatalf("startxref offset %q: %v", rest[:j], err)
	}
	if off <= 0 || off >= len(pdf) || !bytes.HasPrefix(pdf[off:], []byte("xref\n")) {
		t.Fatalf("startxref offset %d does not point to the xref table", off)
	}
	p := off + len("xref\n")
	k := bytes.IndexByte(pdf[p:], '\n')
	var first, count int
	if _, err := fmt.Sscanf(string(pdf[p:p+k]), "%d %d", &first, &count); err != nil || first != 0 {
		t.Fatalf("xref header %q: %v", pdf[p:p+k], err)
	}
	p += k + 1
	objs := make(map[int][]byte, count-1)
	for n := 0; n < count; n++ {
		entry := pdf[p : p+20]
		p += 20
		if n == 0 {
			if string(entry) != "0000000000 65535 f \n" {
				t.Fatalf("free xref entry = %q", entry)
			}
			continue
		}
		var offset, gen int
		var kind string
		if _, err := fmt.Sscanf(strings.TrimSpace(string(entry)), "%d %d %s", &offset, &gen, &kind); err != nil || kind != "n" || gen != 0 {
			t.Fatalf("xref entry %d = %q: %v", n, entry, err)
		}
		want := fmt.Sprintf("%d 0 obj", n)
		if offset >= len(pdf) || !bytes.HasPrefix(pdf[offset:], []byte(want)) {
			t.Fatalf("xref %d offset %d does not point to %q", n, offset, want)
		}
		end := bytes.Index(pdf[offset:], []byte("endobj"))
		if end < 0 {
			t.Fatalf("object %d has no endobj", n)
		}
		objs[n] = pdf[offset : offset+end]
	}
	// Every stream declares its exact length.
	for n, obj := range objs {
		si := bytes.Index(obj, []byte("stream\n"))
		if si < 0 {
			continue
		}
		li := bytes.Index(obj, []byte("/Length "))
		if li < 0 {
			t.Fatalf("stream object %d has no /Length", n)
		}
		lengthField := obj[li+len("/Length "):]
		sp := bytes.IndexByte(lengthField, ' ')
		if sp < 0 {
			sp = bytes.IndexByte(lengthField, '>')
		}
		length, err := strconv.Atoi(string(lengthField[:sp]))
		if err != nil {
			t.Fatalf("object %d /Length: %v", n, err)
		}
		start := si + len("stream\n")
		if start+length > len(obj) || !bytes.HasPrefix(obj[start+length:], []byte("\nendstream")) {
			t.Fatalf("object %d stream length %d does not match its data", n, length)
		}
	}
	return objs
}

func pageObjects(objs map[int][]byte) int {
	n := 0
	for _, obj := range objs {
		if bytes.Contains(obj, []byte("/Type /Page /")) {
			n++
		}
	}
	return n
}

func writeTestPDF(t *testing.T, doc PDFDocument) []byte {
	t.Helper()
	var buf bytes.Buffer
	if err := WritePDF(&buf, doc); err != nil {
		t.Fatalf("WritePDF: %v", err)
	}
	return buf.Bytes()
}

func TestWritePDFStructure(t *testing.T) {
	doc := PDFDocument{
		Title:    "SQL Audit · Informe principal",
		Subtitle: []string{"Rango: 2026-02-01 - 2026-02-02", "Filtros: principal=alice"},
		Sections: []Section{
			{Name: "Resumen", Header: []string{"Métrica", "Valor"}, Rows: [][]string{{"Total", "1000000"}}},
			{Name: "Comentarios", Header: []string{"Texto"}, Rows: [][]string{{`a(b)c\d`}}},
		},
	}
	pdf := writeTestPDF(t, doc)
	objs := parsePDF(t, pdf)
	if got := pageObjects(objs); got != 2 {
		t.Fatalf("page objects = %d, want 2 (one per section)", got)
	}
	var pages int
	for _, obj := range objs {
		if bytes.Contains(obj, []byte("/Type /Pages ")) {
			if _, err := fmt.Sscanf(string(obj[bytes.Index(obj, []byte("/Count "))+len("/Count "):]), "%d", &pages); err != nil {
				t.Fatalf("pages /Count: %v", err)
			}
		}
	}
	if pages != 2 {
		t.Fatalf("pages /Count = %d, want 2", pages)
	}
	if !bytes.Contains(pdf, winAnsi("SQL Audit · Informe principal")) {
		t.Fatal("PDF does not contain the title")
	}
	if !bytes.Contains(pdf, winAnsi("Métrica")) {
		t.Fatal("PDF does not contain the header text")
	}
	if !bytes.Contains(pdf, []byte(`a\(b\)c\\d`)) {
		t.Fatal("PDF does not escape parentheses and backslashes")
	}
	if !bytes.Contains(pdf, winAnsi("Página 1 de 2")) {
		t.Fatal("PDF does not contain the page number")
	}
}

func TestWritePDFMultiPage(t *testing.T) {
	rows := make([][]string, 0, 300)
	for i := 0; i < 300; i++ {
		rows = append(rows, []string{fmt.Sprintf("%d: una fila larga con varias palabras para envolver en la columna", i)})
	}
	doc := PDFDocument{
		Title:    "SQL Audit · Informe principal",
		Subtitle: []string{"Rango: 2026-02-01 - 2026-02-02"},
		Sections: []Section{{Name: "Acciones principales", Header: []string{"Acción"}, Rows: rows}},
	}
	pdf := writeTestPDF(t, doc)
	objs := parsePDF(t, pdf)
	pages := pageObjects(objs)
	if pages < 2 {
		t.Fatalf("page objects = %d, want several", pages)
	}
	for i := 1; i <= pages; i++ {
		if !bytes.Contains(pdf, winAnsi(fmt.Sprintf("Página %d de %d", i, pages))) {
			t.Fatalf("PDF has no page number %d of %d", i, pages)
		}
	}
	// The table header is repeated after every page break.
	if got := bytes.Count(pdf, winAnsi("Acción")); got < pages {
		t.Fatalf("header repeated %d times for %d pages", got, pages)
	}
}

func TestWritePDFSectionStartsOnNewPage(t *testing.T) {
	doc := PDFDocument{
		Title:    "SQL Audit · Informe principal",
		Subtitle: []string{"Rango: 2026-02-01 - 2026-02-02"},
		Sections: []Section{
			{Name: "Resumen", Header: []string{"Métrica", "Valor"}, Rows: [][]string{{"Total", "1"}}},
			{Name: "Acciones", Header: []string{"Acción"}, Rows: [][]string{{"una acción"}}},
			{Name: "Comentarios", Header: []string{"Texto"}, Rows: [][]string{{"un comentario"}}},
		},
	}
	pdf := writeTestPDF(t, doc)
	objs := parsePDF(t, pdf)
	if got := pageObjects(objs); got != 3 {
		t.Fatalf("page objects = %d, want 3 (one per section)", got)
	}
	for i := 1; i <= 3; i++ {
		if !bytes.Contains(pdf, winAnsi(fmt.Sprintf("Página %d de 3", i))) {
			t.Fatalf("PDF has no page number %d of 3", i)
		}
	}
}

func TestWritePDFEmptyReport(t *testing.T) {
	pdf := writeTestPDF(t, PDFDocument{
		Title:    "SQL Audit · Informe instance",
		Sections: []Section{{Name: "Resumen", Header: []string{"Métrica", "Valor"}}},
	})
	parsePDF(t, pdf)
	if !bytes.Contains(pdf, []byte(`\(sin datos\)`)) {
		t.Fatal("empty report does not say (sin datos)")
	}
	if !bytes.Contains(pdf, winAnsi("Página 1 de 1")) {
		t.Fatal("empty report has no page number")
	}
}

func TestWrapTextTruncatesLongWord(t *testing.T) {
	lines := wrapText(strings.Repeat("W", 500), 50, 8, false)
	if len(lines) != 1 {
		t.Fatalf("lines = %d, want 1", len(lines))
	}
	if !strings.HasSuffix(lines[0], "…") {
		t.Fatalf("line %q does not end with an ellipsis", lines[0])
	}
	if w := textWidth(lines[0], 8, false); w > 50 {
		t.Fatalf("line width = %v, want <= 50", w)
	}
}

func TestWinAnsi(t *testing.T) {
	tests := []struct {
		in   string
		want []byte
	}{
		{"Pérez ñ € · – …", []byte{'P', 0xE9, 'r', 'e', 'z', ' ', 0xF1, ' ', 0x80, ' ', 0xB7, ' ', 0x96, ' ', 0x85}},
		{"\u201cfoo\u201d", []byte{0x93, 'f', 'o', 'o', 0x94}},
		{"漢字", []byte("??")},
		{"a\tb\nc", []byte("a b c")},
	}
	for _, tt := range tests {
		got := winAnsi(tt.in)
		if !bytes.Equal(got, tt.want) {
			t.Errorf("winAnsi(%q) = % x, want % x", tt.in, got, tt.want)
		}
		for _, b := range got {
			if b > 0xFF {
				t.Errorf("winAnsi(%q) produced byte %d", tt.in, b)
			}
		}
	}
}

func TestEscapePDF(t *testing.T) {
	if got := string(escapePDF([]byte(`a(b)c\d`))); got != `a\(b\)c\\d` {
		t.Fatalf("escapePDF = %q", got)
	}
}
