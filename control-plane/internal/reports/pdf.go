package reports

import (
	"bytes"
	"fmt"
	"io"
	"math"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/i18n"
)

// A4 portrait geometry in points and the typographic constants of the PDF
// export.
const (
	pdfPageWidth  = 595.28
	pdfPageHeight = 841.89
	pdfMargin     = 44.0
	pdfBottom     = 58.0
	pdfBodySize   = 8.5
	pdfLineHeight = 11.0
	pdfCellPad    = 4.0
	// maxWordWidth is the longest word a column is widened for.
	maxWordWidth = 110.0
)

// PDFDocument is an A4 portrait report: a title, the metadata lines shown in
// the header box (range, previous period, filters) and titled sections.
type PDFDocument struct {
	Title    string
	Subtitle []string
	Sections []Section
	// Instance is the instance named in the footer, empty for none.
	Instance string
	// Generated is the timestamp shown in the header and the footer, printed
	// in its own zone, which the caller states in Subtitle. The zero value
	// means the current UTC time.
	Generated time.Time
	// Lang selects the language of the fixed PDF labels; zero is Spanish.
	Lang i18n.Lang
}

// WritePDF writes doc as a valid PDF 1.4 file using the standard Helvetica and
// Helvetica-Bold fonts with WinAnsi encoding. It needs no dependency beyond
// the standard library.
func WritePDF(w io.Writer, doc PDFDocument) error {
	l := &pdfLayout{doc: doc, contentWidth: pdfPageWidth - 2*pdfMargin}
	l.gen = doc.Generated
	if l.gen.IsZero() {
		l.gen = time.Now().UTC()
	}
	l.renderDocument()
	_, err := w.Write(l.pdfBytes())
	return err
}

// pdfColor is an RGB fill or stroke colour in the 0..1 range.
type pdfColor struct{ r, g, b float64 }

var (
	colorInk        = pdfColor{0.13, 0.15, 0.18}
	colorMuted      = pdfColor{0.42, 0.45, 0.49}
	colorAccent     = pdfColor{0.10, 0.32, 0.48}
	colorHeaderFill = pdfColor{0.91, 0.93, 0.95}
	colorZebra      = pdfColor{0.965, 0.972, 0.978}
	colorBoxFill    = pdfColor{0.96, 0.965, 0.972}
	colorRule       = pdfColor{0.78, 0.81, 0.84}
)

type pdfLayout struct {
	doc          PDFDocument
	gen          time.Time
	pages        [][]byte
	cur          bytes.Buffer
	started      bool
	y            float64
	contentWidth float64
}

func (l *pdfLayout) newPage() {
	if l.started {
		l.pages = append(l.pages, append([]byte(nil), l.cur.Bytes()...))
		l.cur.Reset()
	}
	l.started = true
	l.y = pdfPageHeight - pdfMargin
	if len(l.pages) > 0 {
		l.drawRunningHeader()
	}
}

// breakBefore starts a new page when height would not fit above the footer.
func (l *pdfLayout) breakBefore(height float64) {
	if !l.started || l.y-height < pdfBottom {
		l.newPage()
	}
}

// ---------------------------------------------------------------------------
// Drawing primitives

func (l *pdfLayout) setFill(c pdfColor) {
	fmt.Fprintf(&l.cur, "%.3f %.3f %.3f rg\n", c.r, c.g, c.b)
}

func (l *pdfLayout) setStroke(c pdfColor) {
	fmt.Fprintf(&l.cur, "%.3f %.3f %.3f RG\n", c.r, c.g, c.b)
}

func (l *pdfLayout) fillRect(x, y, w, h float64, c pdfColor) {
	if w <= 0 || h <= 0 {
		return
	}
	l.setFill(c)
	fmt.Fprintf(&l.cur, "%.2f %.2f %.2f %.2f re f\n", x, y, w, h)
}

func (l *pdfLayout) strokeRect(x, y, w, h float64, c pdfColor) {
	l.setStroke(c)
	fmt.Fprintf(&l.cur, "0.5 w %.2f %.2f %.2f %.2f re S\n", x, y, w, h)
}

func (l *pdfLayout) hairline(x1, y, x2 float64, c pdfColor) {
	l.setStroke(c)
	fmt.Fprintf(&l.cur, "0.4 w %.2f %.2f m %.2f %.2f l S\n", x1, y, x2, y)
}

func (l *pdfLayout) textAt(x, y float64, s string, size float64, bold bool) {
	l.textColorAt(x, y, s, size, bold, colorInk)
}

func (l *pdfLayout) textColorAt(x, y float64, s string, size float64, bold bool, c pdfColor) {
	if s == "" {
		return
	}
	font := "F1"
	if bold {
		font = "F2"
	}
	l.setFill(c)
	fmt.Fprintf(&l.cur, "BT /%s %.2f Tf 1 0 0 1 %.2f %.2f Tm (", font, size, x, y)
	l.cur.Write(escapePDF(winAnsi(s)))
	l.cur.WriteString(") Tj ET\n")
}

// ---------------------------------------------------------------------------
// Document layout

func (l *pdfLayout) renderDocument() {
	l.newPage()
	l.drawMasthead()
	l.drawMetadata()
	for _, sec := range l.doc.Sections {
		l.writeSection(sec)
	}
	if l.started {
		l.pages = append(l.pages, append([]byte(nil), l.cur.Bytes()...))
		l.cur.Reset()
		l.started = false
	}
	l.writeFooters()
}

func (l *pdfLayout) generatedLabel() string {
	return l.gen.Format(dateTimeLayout)
}

func (l *pdfLayout) drawMasthead() {
	y := l.y
	ts := i18n.Pick(l.doc.Lang, "generado ", "generated ") + l.generatedLabel()
	tsWidth := textWidth(ts, 8, false)
	l.textColorAt(pdfPageWidth-pdfMargin-tsWidth, y, ts, 8, false, colorMuted)
	// The full title is one text run so exports stay searchable as a whole:
	// the wordmark is its leading product name.
	l.textColorAt(pdfMargin, y, truncateText(l.doc.Title, l.contentWidth-tsWidth-12, 17, true), 17, true, colorInk)
	y -= 12
	l.fillRect(pdfMargin, y, l.contentWidth, 2.4, colorAccent)
	l.y = y - 16
}

func (l *pdfLayout) drawMetadata() {
	if len(l.doc.Subtitle) == 0 {
		return
	}
	var lines []string
	for _, s := range l.doc.Subtitle {
		lines = append(lines, wrapText(s, l.contentWidth-20, 8.5, false)...)
	}
	base := l.y
	boxTop := base + 12
	boxBottom := base - float64(len(lines)-1)*pdfLineHeight - 8
	l.fillRect(pdfMargin, boxBottom, l.contentWidth, boxTop-boxBottom, colorBoxFill)
	l.strokeRect(pdfMargin, boxBottom, l.contentWidth, boxTop-boxBottom, colorRule)
	for i, line := range lines {
		l.textColorAt(pdfMargin+8, base-float64(i)*pdfLineHeight, line, 8.5, false, colorInk)
	}
	l.y = boxBottom - 16
}

func (l *pdfLayout) drawRunningHeader() {
	y := l.y
	l.textColorAt(pdfMargin, y, l.doc.Title, 8, false, colorMuted)
	l.hairline(pdfMargin, y-4, pdfPageWidth-pdfMargin, colorRule)
	l.y = y - 18
}

func (l *pdfLayout) writeSection(sec Section) {
	widths := computeWidths(sec, l.contentWidth)
	// Keep the heading together with its table header and at least two rows.
	l.breakBefore(16 + pdfLineHeight + 1 + 2*pdfLineHeight + 2)
	l.fillRect(pdfMargin, l.y-1.5, 3, 10.5, colorAccent)
	l.textAt(pdfMargin+9, l.y, sec.Name, 10.5, true)
	l.y -= 16
	l.writeTable(sec, widths)
	l.y -= 14
}

func (l *pdfLayout) writeTable(sec Section, widths []float64) {
	cols := len(sec.Header)
	if cols == 0 {
		for _, row := range sec.Rows {
			for _, part := range wrapText(strings.Join(row, "  "), l.contentWidth, pdfBodySize, false) {
				l.breakBefore(pdfLineHeight)
				l.writeLine(part, pdfBodySize, false)
				l.y -= pdfLineHeight
			}
		}
		return
	}
	xs := make([]float64, cols)
	x := pdfMargin
	right := make([]bool, cols)
	for i := 0; i < cols; i++ {
		xs[i] = x
		x += widths[i]
		right[i] = columnIsNumeric(sec, i)
	}
	if len(sec.Rows) == 0 {
		l.breakBefore(pdfLineHeight)
		l.textColorAt(pdfMargin+9, l.y, i18n.Pick(l.doc.Lang, "Sin datos en este periodo.", "No data in this period."), pdfBodySize, false, colorMuted)
		l.y -= pdfLineHeight
		return
	}
	drawHeader := func() {
		if l.y-pdfLineHeight < pdfBottom {
			l.newPage()
		}
		l.fillRect(pdfMargin, l.y-3, l.contentWidth, pdfLineHeight+3, colorHeaderFill)
		for i, h := range sec.Header {
			line := truncateText(h, widths[i]-2*pdfCellPad, pdfBodySize, true)
			tx := xs[i] + pdfCellPad
			if right[i] {
				tx = xs[i] + widths[i] - pdfCellPad - textWidth(line, pdfBodySize, true)
			}
			l.textAt(tx, l.y, line, pdfBodySize, true)
		}
		l.y -= pdfLineHeight
		l.y -= 1
	}
	drawHeader()
	for r, row := range sec.Rows {
		cells := make([][]string, cols)
		lines := 1
		for i := 0; i < cols; i++ {
			v := ""
			if i < len(row) {
				v = row[i]
			}
			cells[i] = wrapCell(v, widths[i]-2*pdfCellPad)
			if len(cells[i]) > lines {
				lines = len(cells[i])
			}
		}
		for n := 0; n < lines; n++ {
			if l.y-pdfLineHeight < pdfBottom {
				l.newPage()
				drawHeader()
			}
			if r%2 == 1 {
				l.fillRect(pdfMargin, l.y-3, l.contentWidth, pdfLineHeight, colorZebra)
			}
			for i := 0; i < cols; i++ {
				if n >= len(cells[i]) {
					continue
				}
				line := cells[i][n]
				if line == "" {
					continue
				}
				tx := xs[i] + pdfCellPad
				if right[i] {
					tx = xs[i] + widths[i] - pdfCellPad - textWidth(line, pdfBodySize, false)
				}
				l.textAt(tx, l.y, line, pdfBodySize, false)
			}
			l.y -= pdfLineHeight
		}
	}
}

func (l *pdfLayout) writeLine(s string, size float64, bold bool) {
	l.textAt(pdfMargin, l.y, s, size, bold)
}

func (l *pdfLayout) writeFooters() {
	total := len(l.pages)
	for i := range l.pages {
		left := "SQL Audit"
		if l.doc.Instance != "" {
			left += " · " + l.doc.Instance
		}
		line := i18n.Pick(l.doc.Lang,
			fmt.Sprintf("%s · Página %d de %d · generado %s", left, i+1, total, l.generatedLabel()),
			fmt.Sprintf("%s · Page %d of %d · generated %s", left, i+1, total, l.generatedLabel()))
		var f bytes.Buffer
		fmt.Fprintf(&f, "0.780 0.810 0.840 RG 0.4 w %.2f 42.00 m %.2f 42.00 l S\n", pdfMargin, pdfPageWidth-pdfMargin)
		fmt.Fprintf(&f, "0.420 0.450 0.490 rg BT /F1 7.5 Tf 1 0 0 1 %.2f 30 Tm (", pdfMargin)
		f.Write(escapePDF(winAnsi(line)))
		f.WriteString(") Tj ET\n")
		l.pages[i] = append(l.pages[i], f.Bytes()...)
	}
}

// ---------------------------------------------------------------------------
// Column widths

// computeWidths measures each column from its header and cells (Helvetica
// metrics), keeps date and numeric columns at least as wide as their content
// and distributes the available width so the table spans the content area.
func computeWidths(sec Section, available float64) []float64 {
	cols := len(sec.Header)
	if cols == 0 {
		return nil
	}
	natural := make([]float64, cols)
	minWidth := make([]float64, cols)
	for i := 0; i < cols; i++ {
		nat := textWidth(sec.Header[i], pdfBodySize, true)
		for _, row := range sec.Rows {
			if i < len(row) {
				if w := textWidth(row[i], pdfBodySize, false); w > nat {
					nat = w
				}
			}
		}
		nat += 2 * pdfCellPad
		natural[i] = nat
		// Text columns may shrink to a readable minimum; numeric and date
		// columns keep their content width so values are never truncated.
		minWidth[i] = 34
		for _, row := range sec.Rows {
			if i >= len(row) {
				continue
			}
			for _, word := range strings.Fields(row[i]) {
				minWidth[i] = math.Max(minWidth[i], math.Min(textWidth(word, pdfBodySize, false)+2*pdfCellPad, maxWordWidth))
			}
		}
		if columnIsNumeric(sec, i) || columnIsDate(sec, i) {
			minWidth[i] = nat
		}
	}
	maxCol := available * 0.6
	if maxCol < 80 {
		maxCol = available
	}
	for i := range natural {
		if natural[i] > maxCol {
			natural[i] = maxCol
		}
		if minWidth[i] > maxCol {
			minWidth[i] = maxCol
		}
		if natural[i] < minWidth[i] {
			natural[i] = minWidth[i]
		}
	}
	total := 0.0
	for _, w := range natural {
		total += w
	}
	switch {
	case total < available:
		extra := available - total
		for i := range natural {
			natural[i] += extra * natural[i] / total
		}
	case total > available:
		shrink := total - available
		pool := 0.0
		for i := range natural {
			pool += natural[i] - minWidth[i]
		}
		if pool <= 0 {
			for i := range natural {
				natural[i] = natural[i] * available / total
			}
			break
		}
		if shrink <= pool {
			for i := range natural {
				natural[i] -= shrink * (natural[i] - minWidth[i]) / pool
			}
			break
		}
		base := 0.0
		for i := range natural {
			natural[i] = minWidth[i]
			base += minWidth[i]
		}
		for i := range natural {
			natural[i] = natural[i] * available / base
		}
	}
	return natural
}

// isDate reports whether v starts like an ISO date, optionally with a time.
func isDate(v string) bool {
	v = strings.TrimSpace(v)
	if len(v) < 10 {
		return false
	}
	for i := 0; i < 10; i++ {
		c := v[i]
		switch i {
		case 4, 7:
			if c != '-' {
				return false
			}
		default:
			if c < '0' || c > '9' {
				return false
			}
		}
	}
	return len(v) == 10 || v[10] == 'T' || v[10] == ' '
}

func columnIsDate(sec Section, i int) bool {
	seen := false
	for _, row := range sec.Rows {
		if i >= len(row) || strings.TrimSpace(row[i]) == "" {
			continue
		}
		seen = true
		if !isDate(row[i]) {
			return false
		}
	}
	return seen
}

func isNumeric(v string) bool {
	v = strings.TrimSpace(v)
	if v == "" || v == "n/a" || v == "nuevo" || v == "new" || v == "—" {
		return true
	}
	if isDate(v) {
		return false
	}
	digits := false
	for _, r := range v {
		switch {
		case r >= '0' && r <= '9':
			digits = true
		case r == '.', r == ',', r == '%', r == '-', r == '+', r == ' ':
		default:
			return false
		}
	}
	return digits
}

func columnIsNumeric(sec Section, i int) bool {
	seen := false
	for _, row := range sec.Rows {
		if i >= len(row) || strings.TrimSpace(row[i]) == "" {
			continue
		}
		seen = true
		if !isNumeric(row[i]) {
			return false
		}
	}
	return seen
}

// ---------------------------------------------------------------------------
// PDF file serialisation

func (l *pdfLayout) pdfBytes() []byte {
	w := newPDFWriter()
	w.buf.WriteString("%PDF-1.4\n%\xE2\xE3\xCF\xD3\n")
	font1 := w.alloc()
	font2 := w.alloc()
	pagesObj := w.alloc()
	var kids []int
	for _, content := range l.pages {
		contentObj := w.alloc()
		w.writeStream(contentObj, content)
		pageObj := w.alloc()
		w.writeObj(pageObj, fmt.Sprintf("<< /Type /Page /Parent %d 0 R /MediaBox [0 0 %.2f %.2f] /Resources << /Font << /F1 %d 0 R /F2 %d 0 R >> >> /Contents %d 0 R >>",
			pagesObj, pdfPageWidth, pdfPageHeight, font1, font2, contentObj))
		kids = append(kids, pageObj)
	}
	refs := make([]string, 0, len(kids))
	for _, k := range kids {
		refs = append(refs, fmt.Sprintf("%d 0 R", k))
	}
	w.writeObj(pagesObj, fmt.Sprintf("<< /Type /Pages /Kids [%s] /Count %d >>", strings.Join(refs, " "), len(kids)))
	catalog := w.alloc()
	w.writeObj(catalog, fmt.Sprintf("<< /Type /Catalog /Pages %d 0 R >>", pagesObj))
	w.writeObj(font1, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>")
	w.writeObj(font2, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>")
	return w.finish(catalog)
}

// pdfWriter serialises numbered objects and their cross-reference table.
type pdfWriter struct {
	buf     bytes.Buffer
	offsets []int
	next    int
}

func newPDFWriter() *pdfWriter {
	return &pdfWriter{offsets: []int{0}, next: 1}
}

func (w *pdfWriter) alloc() int {
	n := w.next
	w.next++
	w.offsets = append(w.offsets, 0)
	return n
}

func (w *pdfWriter) writeObj(num int, body string) {
	w.offsets[num] = w.buf.Len()
	fmt.Fprintf(&w.buf, "%d 0 obj\n%s\nendobj\n", num, body)
}

func (w *pdfWriter) writeStream(num int, data []byte) {
	w.offsets[num] = w.buf.Len()
	fmt.Fprintf(&w.buf, "%d 0 obj\n<< /Length %d >>\nstream\n", num, len(data))
	w.buf.Write(data)
	w.buf.WriteString("\nendstream\nendobj\n")
}

func (w *pdfWriter) finish(root int) []byte {
	xref := w.buf.Len()
	fmt.Fprintf(&w.buf, "xref\n0 %d\n", w.next)
	w.buf.WriteString("0000000000 65535 f \n")
	for n := 1; n < w.next; n++ {
		fmt.Fprintf(&w.buf, "%010d 00000 n \n", w.offsets[n])
	}
	fmt.Fprintf(&w.buf, "trailer\n<< /Size %d /Root %d 0 R >>\nstartxref\n%d\n%%%%EOF\n", w.next, root, xref)
	return w.buf.Bytes()
}

// ---------------------------------------------------------------------------
// Text measurement and encoding

// wrapText breaks s into lines no wider than max points at the given size.
// Words wider than a line are truncated with an ellipsis.
func wrapText(s string, max, size float64, bold bool) []string {
	s = strings.TrimSpace(s)
	if s == "" {
		return []string{""}
	}
	var lines []string
	cur := ""
	for _, word := range strings.Fields(s) {
		if textWidth(word, size, bold) > max {
			word = fitWithEllipsis(word, max, size, bold)
		}
		cand := word
		if cur != "" {
			cand = cur + " " + word
		}
		if cur == "" || textWidth(cand, size, bold) <= max {
			cur = cand
			continue
		}
		lines = append(lines, cur)
		cur = word
	}
	if cur != "" {
		lines = append(lines, cur)
	}
	if len(lines) == 0 {
		return []string{""}
	}
	return lines
}

// wrapCell is wrapText for table cells, where nothing may be lost: a word wider
// than the column continues on the next line, after a separator when it has one.
func wrapCell(s string, max float64) []string {
	var words []string
	for _, word := range strings.Fields(s) {
		for textWidth(word, pdfBodySize, false) > max {
			cut, sep := 0, 0
			for i, r := range word {
				end := i + utf8.RuneLen(r)
				if cut > 0 && textWidth(word[:end], pdfBodySize, false) > max {
					break
				}
				cut = end
				if strings.ContainsRune(`._-\/`, r) {
					sep = end
				}
			}
			if sep > 0 {
				cut = sep
			}
			words = append(words, word[:cut])
			word = word[cut:]
		}
		words = append(words, word)
	}
	return wrapText(strings.Join(words, " "), max, pdfBodySize, false)
}

// truncateText shortens s to one line that fits max, with an ellipsis.
func truncateText(s string, max, size float64, bold bool) string {
	if textWidth(s, size, bold) <= max {
		return s
	}
	return fitWithEllipsis(s, max, size, bold)
}

func fitWithEllipsis(s string, max, size float64, bold bool) string {
	const ellipsis = "…"
	ellipsisWidth := textWidth(ellipsis, size, bold)
	if ellipsisWidth > max {
		return ""
	}
	var out strings.Builder
	for _, r := range s {
		if textWidth(out.String()+string(r), size, bold)+ellipsisWidth > max {
			break
		}
		out.WriteRune(r)
	}
	return out.String() + ellipsis
}

// textWidth is the Helvetica width of s in points.
func textWidth(s string, size float64, bold bool) float64 {
	units := 0
	for _, r := range s {
		units += glyphWidth(r)
	}
	w := float64(units) * size / 1000
	if bold {
		// Helvetica-Bold is slightly wider than Helvetica.
		w *= 1.05
	}
	return w
}

// helveticaWidths holds the Helvetica advance widths in 1/1000 em that differ
// from the 556 default. Only ASCII is tabulated; accented Latin letters keep
// their base letter width closely enough and other runes use the default.
var helveticaWidths = map[rune]int{
	' ': 278, '!': 278, '"': 355, '#': 556, '$': 556, '%': 889, '&': 667, '\'': 191,
	'(': 333, ')': 333, '*': 389, '+': 584, ',': 278, '-': 333, '.': 278, '/': 278,
	':': 278, ';': 278, '<': 584, '=': 584, '>': 584, '?': 556, '@': 1015,
	'A': 667, 'B': 667, 'C': 722, 'D': 722, 'E': 667, 'F': 611, 'G': 778, 'H': 722,
	'I': 278, 'J': 500, 'K': 667, 'L': 556, 'M': 833, 'N': 722, 'O': 778, 'P': 667,
	'Q': 778, 'R': 722, 'S': 667, 'T': 611, 'U': 722, 'V': 667, 'W': 944, 'X': 667,
	'Y': 667, 'Z': 611, '[': 278, '\\': 278, ']': 278, '^': 469, '_': 556, '`': 333,
	'a': 556, 'b': 556, 'c': 500, 'd': 556, 'e': 556, 'f': 278, 'g': 556, 'h': 556,
	'i': 222, 'j': 222, 'k': 500, 'l': 222, 'm': 833, 'n': 556, 'o': 556, 'p': 556,
	'q': 556, 'r': 333, 's': 500, 't': 278, 'u': 556, 'v': 500, 'w': 722, 'x': 500,
	'y': 500, 'z': 500, '{': 334, '|': 260, '}': 334, '~': 584,
}

// glyphWidth is the Helvetica advance width of r in 1/1000 em.
func glyphWidth(r rune) int {
	if w, ok := helveticaWidths[r]; ok {
		return w
	}
	return 556
}

// winAnsiHigh maps the Unicode characters of CP1252 0x80-0x9F that WinAnsi
// encoding can represent. Characters outside it are replaced by '?'.
var winAnsiHigh = map[rune]byte{
	'€': 0x80, '‚': 0x82, 'ƒ': 0x83, '„': 0x84, '…': 0x85, '†': 0x86, '‡': 0x87,
	'ˆ': 0x88, '‰': 0x89, 'Š': 0x8A, '‹': 0x8B, 'Œ': 0x8C, 'Ž': 0x8E,
	'‘': 0x91, '’': 0x92, '“': 0x93, '”': 0x94, '•': 0x95, '–': 0x96, '—': 0x97,
	'˜': 0x98, '™': 0x99, 'š': 0x9A, '›': 0x9B, 'œ': 0x9C, 'ž': 0x9E, 'Ÿ': 0x9F,
}

// winAnsi encodes s in WinAnsi (CP1252). Whitespace controls become spaces,
// other controls and unrepresentable runes are replaced.
func winAnsi(s string) []byte {
	out := make([]byte, 0, len(s))
	for _, r := range s {
		switch {
		case r == '\n' || r == '\r' || r == '\t':
			out = append(out, ' ')
		case r < 0x20 || (r >= 0x7F && r < 0xA0):
			out = append(out, '?')
		case r < 0x7F:
			out = append(out, byte(r))
		case r >= 0xA0 && r <= 0xFF:
			out = append(out, byte(r))
		default:
			if b, ok := winAnsiHigh[r]; ok {
				out = append(out, b)
			} else {
				out = append(out, '?')
			}
		}
	}
	return out
}

// escapePDF escapes the characters that are special inside a PDF literal
// string.
func escapePDF(b []byte) []byte {
	out := make([]byte, 0, len(b))
	for _, c := range b {
		switch c {
		case '(', ')', '\\':
			out = append(out, '\\', c)
		case '\r', '\n':
			out = append(out, ' ')
		default:
			out = append(out, c)
		}
	}
	return out
}
