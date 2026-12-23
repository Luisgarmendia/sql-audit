package reports

import (
	"encoding/csv"
	"io"
	"regexp"
	"strconv"
	"strings"
)

// Section is one titled table of a report export. Name is the section title,
// Header the column names and Rows the table body. A section without rows is
// still written, so an empty report keeps its shape.
type Section struct {
	Name   string
	Header []string
	Rows   [][]string
}

// WriteCSV writes the sections as UTF-8 CSV: one "# <name>" line per section,
// a header row, the rows, and a blank line between sections. Quoting follows
// RFC 4180 (fields with a comma, quote, CR or LF are quoted and quotes are
// doubled) and records end with CRLF. A cell a spreadsheet would run as a
// formula is prefixed with an apostrophe.
func WriteCSV(w io.Writer, sections []Section) error {
	cw := csv.NewWriter(w)
	cw.UseCRLF = true
	for i, sec := range sections {
		if i > 0 {
			if err := cw.Write(nil); err != nil {
				return err
			}
		}
		if err := cw.Write([]string{"# " + sec.Name}); err != nil {
			return err
		}
		if len(sec.Header) > 0 {
			if err := cw.Write(safeRecord(sec.Header)); err != nil {
				return err
			}
		}
		for _, row := range sec.Rows {
			if err := cw.Write(safeRecord(row)); err != nil {
				return err
			}
		}
	}
	cw.Flush()
	return cw.Error()
}

// plainNumber matches the signed numbers and percentages left as they are.
var plainNumber = regexp.MustCompile(`^[+-]?\d+(\.\d+)?%?$`)

func safeRecord(row []string) []string {
	out := make([]string, len(row))
	for i, v := range row {
		if v != "" && strings.ContainsRune("=+-@\t\r", rune(v[0])) && !plainNumber.MatchString(v) {
			v = "'" + v
		}
		out[i] = v
	}
	return out
}

// Int formats a count without grouping separators.
func Int(n int64) string { return strconv.FormatInt(n, 10) }

// Percent formats a percentage change with a dot decimal separator and no
// grouping. A nil change (the previous count was zero) is "n/a".
func Percent(v *float64) string {
	if v == nil {
		return "n/a"
	}
	return strconv.FormatFloat(*v, 'f', 1, 64) + "%"
}
