package reports

import (
	"bytes"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"testing"
	"time"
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

// contentStreams returns the page content streams in page order.
func contentStreams(objs map[int][]byte) [][]byte {
	var nums []int
	for n, obj := range objs {
		if bytes.Contains(obj, []byte("stream\n")) {
			nums = append(nums, n)
		}
	}
	sort.Ints(nums)
	out := make([][]byte, 0, len(nums))
	for _, n := range nums {
		obj := objs[n]
		start := bytes.Index(obj, []byte("stream\n")) + len("stream\n")
		end := bytes.LastIndex(obj, []byte("\nendstream"))
		out = append(out, obj[start:end])
	}
	return out
}

// textRun is one drawn text fragment with its baseline position.
type textRun struct {
	x, y float64
	text string
}

func unescapePDF(s string) string {
	var b strings.Builder
	for i := 0; i < len(s); i++ {
		if s[i] == '\\' && i+1 < len(s) {
			i++
		}
		b.WriteByte(s[i])
	}
	return b.String()
}

// textRuns parses the text drawing operators of a content stream.
func textRuns(content []byte) []textRun {
	var runs []textRun
	for _, line := range bytes.Split(content, []byte("\n")) {
		i := bytes.Index(line, []byte(" Tm ("))
		if i < 0 || !bytes.HasSuffix(line, []byte(") Tj ET")) {
			continue
		}
		fields := strings.Fields(string(line[:i]))
		if len(fields) < 2 {
			continue
		}
		x, errX := strconv.ParseFloat(fields[len(fields)-2], 64)
		y, errY := strconv.ParseFloat(fields[len(fields)-1], 64)
		if errX != nil || errY != nil {
			continue
		}
		raw := line[i+len(" Tm (") : len(line)-len(") Tj ET")]
		runs = append(runs, textRun{x: x, y: y, text: unescapePDF(string(raw))})
	}
	return runs
}

func writeTestPDF(t *testing.T, doc PDFDocument) []byte {
	t.Helper()
	if doc.Generated.IsZero() {
		doc.Generated = time.Date(2026, 12, 24, 12, 0, 0, 0, time.UTC)
	}
	var buf bytes.Buffer
	if err := WritePDF(&buf, doc); err != nil {
		t.Fatalf("WritePDF: %v", err)
	}
	return buf.Bytes()
}

func findRun(runs []textRun, prefix string) (textRun, bool) {
	for _, r := range runs {
		if strings.HasPrefix(r.text, prefix) {
			return r, true
		}
	}
	return textRun{}, false
}

func TestWritePDFStructure(t *testing.T) {
	doc := PDFDocument{
		Title:    "SQL Audit · Informe principal",
		Instance: "evodb",
		Subtitle: []string{"Rango: 2026-02-01 - 2026-02-02", "Filtros: Usuario: alice"},
		Sections: []Section{
			{Name: "Resumen", Header: []string{"Métrica", "Valor"}, Rows: [][]string{{"Total", "1000000"}}},
			{Name: "Comentarios", Header: []string{"Texto"}, Rows: [][]string{{`a(b)c\d`}}},
		},
	}
	pdf := writeTestPDF(t, doc)
	objs := parsePDF(t, pdf)
	// Short sections flow on the same page instead of forcing a page each.
	if got := pageObjects(objs); got != 1 {
		t.Fatalf("page objects = %d, want 1", got)
	}
	if !bytes.Contains(pdf, winAnsi("SQL Audit")) {
		t.Fatal("PDF does not contain the wordmark")
	}
	if !bytes.Contains(pdf, winAnsi("Informe principal")) {
		t.Fatal("PDF does not contain the report title")
	}
	if !bytes.Contains(pdf, winAnsi("Métrica")) {
		t.Fatal("PDF does not contain the header text")
	}
	if !bytes.Contains(pdf, winAnsi("Rango:")) || !bytes.Contains(pdf, winAnsi("2026-02-01 - 2026-02-02")) {
		t.Fatal("PDF does not contain the metadata range")
	}
	if !bytes.Contains(pdf, winAnsi("generado 2026-12-24 12:00:00")) {
		t.Fatal("PDF does not contain the generated timestamp")
	}
	if !bytes.Contains(pdf, []byte(`a\(b\)c\\d`)) {
		t.Fatal("PDF does not escape parentheses and backslashes")
	}
	if !bytes.Contains(pdf, winAnsi("Página 1 de 1")) {
		t.Fatal("PDF does not contain the page number")
	}
	if !bytes.Contains(pdf, winAnsi("SQL Audit · evodb · Página 1 de 1")) {
		t.Fatal("PDF footer does not carry the instance")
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

func TestWritePDFSectionsFlow(t *testing.T) {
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
	if got := pageObjects(objs); got != 1 {
		t.Fatalf("page objects = %d, want 1 (sections flow)", got)
	}
	for _, name := range []string{"Resumen", "Acciones", "Comentarios"} {
		if !bytes.Contains(pdf, winAnsi(name)) {
			t.Fatalf("PDF does not contain section %q", name)
		}
	}
}

func TestWritePDFEmptyReport(t *testing.T) {
	pdf := writeTestPDF(t, PDFDocument{
		Title:    "SQL Audit · Informe instance",
		Sections: []Section{{Name: "Resumen", Header: []string{"Métrica", "Valor"}}},
	})
	parsePDF(t, pdf)
	if !bytes.Contains(pdf, winAnsi("Sin datos en este periodo.")) {
		t.Fatal("empty report does not say it has no data")
	}
	if !bytes.Contains(pdf, winAnsi("Página 1 de 1")) {
		t.Fatal("empty report has no page number")
	}
	if bytes.Contains(pdf, winAnsi("Métrica")) {
		t.Fatal("empty section still draws its table header")
	}
}

// The generated stamp keeps the zone of Generated, which the header names.
func TestWritePDFGeneratedZone(t *testing.T) {
	pdf := writeTestPDF(t, PDFDocument{Title: "t", Generated: time.Date(2026, 12, 24, 6, 30, 5, 0, time.FixedZone("", -6*3600))})
	if !bytes.Contains(pdf, winAnsi("generado 2026-12-24 06:30:05")) || bytes.Contains(pdf, []byte("UTC")) {
		t.Fatal("generated stamp is not in the report zone")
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

// TestWinAnsiLatin1AndPunctuation pins every character the PDF text needs:
// Latin-1 accented letters, Spanish punctuation and the CP1252 punctuation.
func TestWinAnsiLatin1AndPunctuation(t *testing.T) {
	want := map[rune]byte{
		'á': 0xE1, 'é': 0xE9, 'í': 0xED, 'ó': 0xF3, 'ú': 0xFA,
		'ñ': 0xF1, 'Ñ': 0xD1, 'ü': 0xFC, 'Ü': 0xDC, '¿': 0xBF, '¡': 0xA1,
		'·': 0xB7, '–': 0x96, '—': 0x97, '€': 0x80, '…': 0x85, '“': 0x93, '”': 0x94,
	}
	runes := make([]rune, 0, len(want))
	for r := range want {
		runes = append(runes, r)
	}
	sort.Slice(runes, func(i, j int) bool { return runes[i] < runes[j] })
	for _, r := range runes {
		got := winAnsi(string(r))
		if len(got) != 1 || got[0] != want[r] {
			t.Errorf("winAnsi(%q) = % x, want %02x", r, got, want[r])
		}
	}
	// The whole Latin-1 range is passed through unchanged.
	var latin1 []rune
	var latin1Want []byte
	for r := rune(0xA0); r <= 0xFF; r++ {
		latin1 = append(latin1, r)
		latin1Want = append(latin1Want, byte(r))
	}
	if got := winAnsi(string(latin1)); !bytes.Equal(got, latin1Want) {
		t.Errorf("Latin-1 range does not round-trip")
	}
	if got := winAnsi("漢"); !bytes.Equal(got, []byte("?")) {
		t.Errorf("winAnsi(CJK) = % x, want ?", got)
	}
}

func TestEscapePDF(t *testing.T) {
	if got := string(escapePDF([]byte(`a(b)c\d`))); got != `a\(b\)c\\d` {
		t.Fatalf("escapePDF = %q", got)
	}
}

// TestRowBaselines checks that every cell of a table row shares one baseline
// and that rows advance downward.
func TestRowBaselines(t *testing.T) {
	doc := PDFDocument{
		Title: "SQL Audit · Informe",
		Sections: []Section{{
			Name:   "Filas",
			Header: []string{"Columna A", "Columna B", "Columna C"},
			Rows: [][]string{
				{"r0c0", "r0c1", "r0c2"},
				{"r1c0-un-nombre-bastante-largo-que-necesita-varias-lineas", "r1c1", "r1c2"},
				{"r2c0", "r2c1", "r2c2"},
			},
		}},
	}
	objs := parsePDF(t, writeTestPDF(t, doc))
	var runs []textRun
	for _, content := range contentStreams(objs) {
		runs = append(runs, textRuns(content)...)
	}
	rowY := func(row int) float64 {
		y := -1.0
		for col := 0; col < 3; col++ {
			r, ok := findRun(runs, fmt.Sprintf("r%dc%d", row, col))
			if !ok {
				t.Fatalf("row %d column %d not found", row, col)
			}
			if y < 0 {
				y = r.y
				continue
			}
			if r.y != y {
				t.Fatalf("row %d: column %d baseline %v, want %v", row, col, r.y, y)
			}
		}
		return y
	}
	y0, y1, y2 := rowY(0), rowY(1), rowY(2)
	if !(y0 > y1 && y1 > y2) {
		t.Fatalf("row baselines %v %v %v do not advance downward", y0, y1, y2)
	}
}

// TestRowExtractionWithPDFToText renders a table and reads it back with the
// external pdftotext, checking that each row's label and value stay together.
func TestRowExtractionWithPDFToText(t *testing.T) {
	pdftotext, err := exec.LookPath("pdftotext")
	if err != nil {
		t.Skip("pdftotext not available")
	}
	doc := PDFDocument{
		Title:    "SQL Audit · Informe principal",
		Subtitle: []string{"Rango: 2026-12-17 - 2026-12-24"},
		Sections: []Section{{
			Name:   "Objetos principales",
			Header: []string{"Objeto", "Eventos"},
			Rows: [][]string{
				{"RRHH.Tbl_Pla_ControlPartidaErp", "591"},
				{"evodb.dbo.AuditEvents", "590"},
				{"Integracion.dbo.tabla", "573"},
			},
		}},
	}
	path := filepath.Join(t.TempDir(), "informe.pdf")
	if err := os.WriteFile(path, writeTestPDF(t, doc), 0o600); err != nil {
		t.Fatalf("write sample: %v", err)
	}
	out, err := exec.Command(pdftotext, "-raw", path, "-").Output()
	if err != nil {
		t.Fatalf("pdftotext: %v", err)
	}
	lines := strings.Split(string(out), "\n")
	for _, row := range doc.Sections[0].Rows {
		label, value := row[0], row[1]
		found := false
		for _, line := range lines {
			if strings.Contains(line, label) {
				found = true
				li, vi := strings.Index(line, label), strings.Index(line, value)
				if vi < 0 {
					t.Fatalf("line %q pairs %q without its value %q", line, label, value)
				}
				if vi < li {
					t.Fatalf("line %q draws the value before its label", line)
				}
				break
			}
		}
		if !found {
			t.Fatalf("pdftotext output has no line for %q:\n%s", label, out)
		}
	}
}

func TestColumnWidths(t *testing.T) {
	sec := Section{
		Header: []string{"Objeto", "Eventos"},
		Rows: [][]string{
			{"RRHH.Tbl_Pla_ControlPartidaErp_con_un_nombre_extremadamente_largo_para_forzar_el_ajuste", "591"},
			{"evodb.dbo.AuditEvents", "1545"},
		},
	}
	widths := computeWidths(sec, 500)
	if len(widths) != 2 {
		t.Fatalf("widths = %d, want 2", len(widths))
	}
	total := widths[0] + widths[1]
	if total < 499 || total > 501 {
		t.Fatalf("widths sum = %v, want the available 500", total)
	}
	if !columnIsNumeric(sec, 1) {
		t.Fatal("Eventos column should be numeric (right aligned)")
	}
	// The numeric column keeps its content width, so 1545 is never truncated.
	if got := wrapText("1545", widths[1]-2*pdfCellPad, pdfBodySize, false); len(got) != 1 || got[0] != "1545" {
		t.Fatalf("numeric column %v truncates 1545: %q", widths[1], got)
	}

	// Under pressure the text column shrinks while the numeric one keeps its
	// content width.
	narrow := computeWidths(sec, 120)
	if got := wrapText("1545", narrow[1]-2*pdfCellPad, pdfBodySize, false); len(got) != 1 || got[0] != "1545" {
		t.Fatalf("narrow numeric column %v truncates 1545: %q", narrow[1], got)
	}
	if narrow[0] >= widths[0] {
		t.Fatalf("text column %v did not shrink under pressure (was %v)", narrow[0], widths[0])
	}
}

func TestColumnWidthsProtectDates(t *testing.T) {
	sec := Section{
		Header: []string{"Instancia", "Eventos", "Fallidos", "Primero", "Último"},
		Rows: [][]string{
			{"evodb", "1454", "3", "2026-12-17T00:00:00Z", "2026-12-23T23:59:59Z"},
			{"Integracion", "26", "0", "2026-12-18T00:00:00Z", "2026-12-19T00:00:00Z"},
		},
	}
	if !columnIsDate(sec, 3) || !columnIsDate(sec, 4) {
		t.Fatal("date columns not detected")
	}
	widths := computeWidths(sec, 500)
	for _, i := range []int{3, 4} {
		for _, row := range sec.Rows {
			lines := wrapText(row[i], widths[i]-2*pdfCellPad, pdfBodySize, false)
			if len(lines) != 1 || lines[0] != row[i] {
				t.Fatalf("date column %d truncates %q: %q", i, row[i], lines)
			}
		}
	}
}

// TestKeepHeadingWithRows checks that a section heading never ends a page
// without at least two of its rows.
func TestKeepHeadingWithRows(t *testing.T) {
	doc := PDFDocument{Title: "SQL Audit · Informe"}
	for i := 0; i < 40; i++ {
		doc.Sections = append(doc.Sections, Section{
			Name:   fmt.Sprintf("Seccion%02d", i),
			Header: []string{"Campo", "Valor"},
			Rows: [][]string{
				{fmt.Sprintf("s%02dr0", i), "1"},
				{fmt.Sprintf("s%02dr1", i), "2"},
			},
		})
	}
	objs := parsePDF(t, writeTestPDF(t, doc))
	for p, content := range contentStreams(objs) {
		runs := textRuns(content)
		for i, r := range runs {
			if !strings.HasPrefix(r.text, "Seccion") {
				continue
			}
			rows := 0
			for _, after := range runs[i+1:] {
				if strings.HasPrefix(after.text, "s") && strings.Contains(after.text, "r") {
					rows++
				}
			}
			if rows < 2 {
				t.Fatalf("page %d: heading %q has only %d rows after it", p+1, r.text, rows)
			}
		}
	}
}

func TestGlyphWidths(t *testing.T) {
	if got := textWidth("W", 10, false); got != 9.44 {
		t.Fatalf("width of W = %v, want 9.44", got)
	}
	if got := textWidth("i", 10, false); got != 2.22 {
		t.Fatalf("width of i = %v, want 2.22", got)
	}
	if got := textWidth("漢", 10, false); got != 5.56 {
		t.Fatalf("width of CJK = %v, want the 556 default", got)
	}
}

// A table never cuts a value: short words keep their column and a word wider
// than its column continues on the next line.
func TestTableCellsAreNotTruncated(t *testing.T) {
	long := "Contabilidad.Tbl_" + strings.Repeat("MovimientosBancarios", 12)
	row := []string{long, "SQLREPORTES-02", "CORP\\maria.fernandez", "GRANT", strings.Repeat("palabra ", 40)}
	pdf := writeTestPDF(t, PDFDocument{Title: "t", Sections: []Section{{Name: "s", Header: []string{"a", "b", "c", "d", "e"}, Rows: [][]string{row}}}})
	var drawn strings.Builder
	var runs []textRun
	for _, content := range contentStreams(parsePDF(t, pdf)) {
		runs = append(runs, textRuns(content)...)
	}
	first, ok := findRun(runs, "Contab")
	if !ok {
		t.Fatal("first column not drawn")
	}
	for _, r := range runs {
		if r.x == first.x && r.y <= first.y && r.y > 60 {
			drawn.WriteString(r.text)
		}
	}
	if drawn.String() != long {
		t.Errorf("first column drew %q, want %q", drawn.String(), long)
	}
	for _, want := range row[1:4] {
		if _, ok := findRun(runs, want); !ok {
			t.Errorf("value %q is not drawn whole", want)
		}
	}
}
