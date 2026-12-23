package reports

import (
	"encoding/csv"
	"io"
	"strconv"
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
// doubled) and records end with CRLF.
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
			if err := cw.Write(sec.Header); err != nil {
				return err
			}
		}
		for _, row := range sec.Rows {
			if err := cw.Write(row); err != nil {
				return err
			}
		}
	}
	cw.Flush()
	return cw.Error()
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
