package reports

import (
	"bytes"
	"fmt"
	"io"
	"strings"
)

// A4 portrait geometry in points and the typographic constants of the PDF
// export.
const (
	pdfPageWidth  = 595.28
	pdfPageHeight = 841.89
	pdfMargin     = 40.0
	pdfBottom     = 62.0
	pdfBodySize   = 8.5
	pdfLineHeight = 11.0
)

// PDFDocument is a simple A4 portrait text document: a title, subtitle lines
// (range and filters) and titled tables.
type PDFDocument struct {
	Title    string
	Subtitle []string
	Sections []Section
}

// WritePDF writes doc as a valid PDF 1.4 file using the standard Helvetica and
// Helvetica-Bold fonts with WinAnsi encoding. It needs no dependency beyond
// the standard library.
func WritePDF(w io.Writer, doc PDFDocument) error {
	l := &pdfLayout{doc: doc, contentWidth: pdfPageWidth - 2*pdfMargin}
	l.renderDocument()
	_, err := w.Write(l.pdfBytes())
	return err
}

type pdfLayout struct {
	doc          PDFDocument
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
}

// breakBefore starts a new page when height would not fit above the footer.
func (l *pdfLayout) breakBefore(height float64) {
	if !l.started || l.y-height < pdfBottom {
		l.newPage()
	}
}

func (l *pdfLayout) renderDocument() {
	l.newPage()
	l.writeLine(l.doc.Title, 16, true)
	l.y -= 6
	for _, line := range l.doc.Subtitle {
		for _, part := range wrapText(line, l.contentWidth, 9, false) {
			l.breakBefore(pdfLineHeight)
			l.writeLine(part, 9, false)
			l.y -= pdfLineHeight
		}
	}
	l.y -= 8
	for i, sec := range l.doc.Sections {
		if i == 0 {
			l.breakBefore(24)
		} else {
			// One page per section: every section after the first starts
			// on a new page, while a section longer than a page keeps
			// continuing on the following ones.
			l.newPage()
		}
		l.writeLine(sec.Name, 11, true)
		l.y -= 15
		l.writeTable(sec)
		l.y -= 10
	}
	if l.started {
		l.pages = append(l.pages, append([]byte(nil), l.cur.Bytes()...))
		l.cur.Reset()
		l.started = false
	}
	for i := range l.pages {
		var footer bytes.Buffer
		fmt.Fprintf(&footer, "BT /F1 8 Tf 1 0 0 1 %.2f 30 Tm (", pdfMargin)
		footer.Write(escapePDF(winAnsi(fmt.Sprintf("Página %d de %d", i+1, len(l.pages)))))
		footer.WriteString(") Tj ET\n")
		l.pages[i] = append(l.pages[i], footer.Bytes()...)
	}
}

func (l *pdfLayout) writeLine(s string, size float64, bold bool) {
	l.textAt(pdfMargin, l.y, s, size, bold)
}

func (l *pdfLayout) textAt(x, y float64, s string, size float64, bold bool) {
	font := "F1"
	if bold {
		font = "F2"
	}
	fmt.Fprintf(&l.cur, "BT /%s %.2f Tf 1 0 0 1 %.2f %.2f Tm (", font, size, x, y)
	l.cur.Write(escapePDF(winAnsi(s)))
	l.cur.WriteString(") Tj ET\n")
}

func (l *pdfLayout) writeTable(sec Section) {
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
	colWidth := l.contentWidth / float64(cols)
	drawHeader := func() {
		if l.y-pdfLineHeight < pdfBottom {
			l.newPage()
		}
		for i, h := range sec.Header {
			l.textAt(pdfMargin+float64(i)*colWidth+2, l.y, truncateText(h, colWidth-4, pdfBodySize, true), pdfBodySize, true)
		}
		l.y -= pdfLineHeight
		fmt.Fprintf(&l.cur, "0.5 w %.2f %.2f m %.2f %.2f l S\n", pdfMargin, l.y+3, pdfMargin+l.contentWidth, l.y+3)
		l.y -= 2
	}
	drawHeader()
	if len(sec.Rows) == 0 {
		l.breakBefore(pdfLineHeight)
		l.writeLine("(sin datos)", pdfBodySize, false)
		l.y -= pdfLineHeight
		return
	}
	for _, row := range sec.Rows {
		cells := make([][]string, cols)
		lines := 1
		for i := 0; i < cols; i++ {
			v := ""
			if i < len(row) {
				v = row[i]
			}
			cells[i] = wrapText(v, colWidth-4, pdfBodySize, false)
			if len(cells[i]) > lines {
				lines = len(cells[i])
			}
		}
		for n := 0; n < lines; n++ {
			if l.y-pdfLineHeight < pdfBottom {
				l.newPage()
				drawHeader()
			}
			for i := 0; i < cols; i++ {
				if n < len(cells[i]) {
					l.textAt(pdfMargin+float64(i)*colWidth+2, l.y, cells[i][n], pdfBodySize, false)
				}
			}
			l.y -= pdfLineHeight
		}
	}
}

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

// textWidth estimates the Helvetica width of s in points.
func textWidth(s string, size float64, bold bool) float64 {
	units := 0
	for _, r := range s {
		units += glyphWidth(r)
	}
	w := float64(units) * size / 1000
	if bold {
		w *= 1.05
	}
	return w
}

// glyphWidth is the Helvetica advance width of r in 1/1000 em, approximated
// with the standard groups of the font metrics.
func glyphWidth(r rune) int {
	switch {
	case r == ' ':
		return 278
	case r >= '0' && r <= '9':
		return 556
	case strings.ContainsRune("iljIJ.,:;'|!()[]", r):
		return 278
	case strings.ContainsRune("mwMW@", r):
		return 833
	case r >= 'A' && r <= 'Z':
		return 667
	case r == '…':
		return 1000
	default:
		return 500
	}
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
