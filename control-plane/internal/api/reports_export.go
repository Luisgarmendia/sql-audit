package api

import (
	"bytes"
	"context"
	"fmt"
	"log/slog"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/reports"
)

// exportKinds are the report kinds accepted by /api/reports/export.
var exportKinds = []string{"principal", "instance", "risk", "trends"}

// exportFormats are the accepted export encodings.
var exportFormats = []string{"csv", "pdf"}

// exportDocument is one report export: the metadata shared by every format
// and the sections built from the same response as the screen report.
type exportDocument struct {
	kind     string
	rng      reportRangeResponse
	filters  []string
	instance string
	sections []reports.Section
}

// presenter writes the values of an export: machine values for CSV, Spanish
// text and local dates for the PDF.
type presenter struct {
	pdf bool
	rng reportRangeResponse
}

// pick chooses the CSV or the PDF form of a title or label.
func (p presenter) pick(csv, pdf string) string {
	if p.pdf {
		return pdf
	}
	return csv
}

// time renders an RFC3339 value of a report response.
func (p presenter) time(v string) string {
	t, err := time.Parse(time.RFC3339Nano, v)
	if !p.pdf || err != nil {
		return p.rng.local(v)
	}
	return reports.DateTime(t, p.rng.window.Location)
}

// seen renders an optional first or last event time.
func (p presenter) seen(v *string) string {
	if v == nil {
		return p.pick("", "Sin datos")
	}
	return p.time(*v)
}

// bucket renders the start of a day or hour bucket; CSV keeps it as sent.
func (p presenter) bucket(v string, hour bool) string {
	t, err := time.Parse(time.RFC3339, v)
	switch {
	case !p.pdf || err != nil:
		return v
	case hour:
		return reports.HourLabel(t, p.rng.window.Location)
	}
	return t.In(p.rng.window.Location).Format("2006-01-02")
}

func (p presenter) count(n int64) string {
	if p.pdf {
		return reports.Grouped(n)
	}
	return reports.Int(n)
}

func (p presenter) category(c string) string { return p.pick(c, reports.CategoryLabel(c)) }

// change renders a percentage against the previous period. A nil change (the
// previous count was zero) is "nuevo" in the PDF, as in the web console,
// unless there are no events now either.
func (p presenter) change(v *float64, current int64) string {
	if p.pdf && v == nil {
		if current == 0 {
			return "—"
		}
		return "nuevo"
	}
	return reports.Percent(v)
}

func oneOf(v string, allowed []string) bool {
	for _, a := range allowed {
		if v == a {
			return true
		}
	}
	return false
}

// local renders an RFC3339 value of a report response in the report zone.
func (r reportRangeResponse) local(v string) string {
	t, err := time.Parse(time.RFC3339Nano, v)
	if err != nil {
		return v
	}
	return t.In(r.window.Location).Format(time.RFC3339Nano)
}

func (r reportRangeResponse) localPtr(v *string) string {
	if v == nil {
		return ""
	}
	return r.local(*v)
}

// fileDays are the days in the export file name: the requested local days, the
// local days of a range preset or the UTC days of from and to.
func (r reportRangeResponse) fileDays() (string, string) {
	if r.window.FirstDay != "" {
		return r.window.FirstDay, r.window.LastDay
	}
	return r.fileDay(r.From), r.fileDay(r.To)
}

// fileDay is the day of a bound in file names: the local day for a range
// preset, the UTC day for from and to.
func (r reportRangeResponse) fileDay(v string) string {
	if r.window.Preset != "" {
		v = r.local(v)
	}
	const day = "2006-01-02"
	if len(v) >= len(day) {
		return v[:len(day)]
	}
	return v
}

// pdfTitles names each report kind in the PDF.
var pdfTitles = map[string]string{
	"principal": "Informe de usuario",
	"instance":  "Informe de instancia",
	"risk":      "Informe de actividad para revisar",
	"trends":    "Informe de tendencias",
}

// pdfHeader is the header box of the PDF. It states the zone of every date in
// the document once.
func (d exportDocument) pdfHeader() []string {
	p := presenter{pdf: true, rng: d.rng}
	var filters []string
	for _, f := range d.filters {
		key, value, _ := strings.Cut(f, "=")
		switch key {
		case "principal":
			f = "Usuario: " + value
		case "instancia":
			if d.instance == "" {
				value = "Todas las instancias"
			}
			f = "Instancia: " + value
		case "preset":
			f = "Consulta: " + reports.PresetLabel(value)
		case "dba":
			f = "Usuarios DBA permitidos: " + value
		case "timezone":
			continue
		}
		filters = append(filters, f)
	}
	return []string{
		"Periodo: " + p.time(d.rng.From) + " a " + p.time(d.rng.To),
		"Periodo anterior: " + p.time(d.rng.PreviousFrom) + " a " + p.time(d.rng.PreviousTo),
		"Zona horaria: " + d.rng.Timezone,
		"Filtros: " + strings.Join(filters, "; "),
	}
}

// render serialises the document and returns its content type. now stamps the
// PDF.
func (d exportDocument) render(format string, now time.Time, buf *bytes.Buffer) (string, error) {
	switch format {
	case "csv":
		return "text/csv; charset=utf-8", reports.WriteCSV(buf, d.sections)
	case "pdf":
		doc := reports.PDFDocument{Title: "SQL Audit · " + pdfTitles[d.kind], Subtitle: d.pdfHeader(), Instance: d.instance,
			Sections: d.sections, Generated: now.In(d.rng.window.Location)}
		return "application/pdf", reports.WritePDF(buf, doc)
	}
	return "", fmt.Errorf("unknown export format %q", format)
}

func (s *server) handleReportExport(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	kind := strings.TrimSpace(q.Get("kind"))
	format := strings.TrimSpace(q.Get("format"))
	if !oneOf(kind, exportKinds) {
		writeError(w, http.StatusBadRequest, "kind must be one of "+strings.Join(exportKinds, ", "))
		return
	}
	if !oneOf(format, exportFormats) {
		writeError(w, http.StatusBadRequest, "format must be "+strings.Join(exportFormats, " or "))
		return
	}
	filters := url.Values{}
	for k, v := range q {
		if k != "kind" && k != "format" {
			filters[k] = v
		}
	}
	doc, err := s.buildExport(r.Context(), kind, format == "pdf", filters)
	if err != nil {
		s.writeReportError(w, err, "report export failed")
		return
	}
	var buf bytes.Buffer
	contentType, err := doc.render(format, s.now(), &buf)
	if err != nil {
		s.internalError(w, "report export failed", err)
		return
	}
	w.Header().Set("Content-Type", contentType)
	first, last := doc.rng.fileDays()
	w.Header().Set("Content-Disposition", fmt.Sprintf(`attachment; filename="%s-%s-%s.%s"`, kind, first, last, format))
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(buf.Bytes())
}

// BuildReportExport renders a report export with the same builders as
// GET /api/reports/export. It is used by the scheduled report job.
func BuildReportExport(ctx context.Context, st Store, log *slog.Logger, now func() time.Time, kind, format string, q url.Values) ([]byte, string, error) {
	if log == nil {
		log = slog.Default()
	}
	if now == nil {
		now = time.Now
	}
	if !oneOf(kind, exportKinds) {
		return nil, "", reportInputError{msg: "kind must be one of " + strings.Join(exportKinds, ", ")}
	}
	if !oneOf(format, exportFormats) {
		return nil, "", reportInputError{msg: "format must be " + strings.Join(exportFormats, " or ")}
	}
	s := &server{store: st, log: log, now: now}
	doc, err := s.buildExport(ctx, kind, format == "pdf", q)
	if err != nil {
		return nil, "", err
	}
	var buf bytes.Buffer
	contentType, err := doc.render(format, now(), &buf)
	if err != nil {
		return nil, "", err
	}
	return buf.Bytes(), contentType, nil
}

// buildExport loads the report behind kind with the report's own filters and
// turns its response into the export sections.
func (s *server) buildExport(ctx context.Context, kind string, pdf bool, q url.Values) (exportDocument, error) {
	switch kind {
	case "principal":
		rep, err := s.loadPrincipalReport(ctx, q)
		if err != nil {
			return exportDocument{}, err
		}
		filters := []string{"principal=" + rep.Principal}
		if rep.Instance != "" {
			filters = append(filters, "instancia="+rep.Instance)
		}
		p := presenter{pdf: pdf, rng: rep.Range}
		doc := exportDocument{kind: kind, rng: rep.Range, filters: filters, instance: rep.Instance}
		doc.add(p,
			summarySection(p, rep.Summary),
			categorySection(p, rep.Summary.ByCategory),
			topSection(p, "Acciones principales (Top 10)", "Acción", rep.TopActions),
			topSection(p, "Objetos principales (Top 10)", "Objeto", rep.TopObjects),
			topSection(p, "Bases de datos principales (Top 10)", "Base de datos", rep.TopDatabases),
			topSection(p, p.pick("Hosts de cliente principales (Top 10)", "Equipos cliente principales (Top 10)"), p.pick("Host", "Equipo"), rep.TopClientHosts),
			instanceSection(p, rep),
			seriesSection(p, "Tendencias por día", "Fecha", false, rep.Trends.Day),
			seriesSection(p, "Tendencias por hora", "Hora", true, rep.Trends.Hour),
			previousSection(p, rep.Summary, rep.Trends.Previous),
		)
		doc.addDecision(p, rep.LatestDecision)
		return doc, nil
	case "instance":
		rep, err := s.loadInstanceReport(ctx, q)
		if err != nil {
			return exportDocument{}, err
		}
		filters := []string{"instancia=" + rep.Instance}
		if rep.Instance == "" {
			filters = []string{"instancia=todas"}
		}
		p := presenter{pdf: pdf, rng: rep.Range}
		doc := exportDocument{kind: kind, rng: rep.Range, filters: filters, instance: rep.Instance}
		doc.add(p,
			summarySection(p, rep.Summary),
			categorySection(p, rep.Summary.ByCategory),
			topSection(p, p.pick("Principales usuarios (Top 10)", "Usuarios principales (Top 10)"), "Usuario", rep.TopPrincipals),
			topSection(p, "Objetos principales (Top 10)", "Objeto", rep.TopObjects),
			topSection(p, p.pick("Fallos por usuario (Top 10)", "Usuarios con más fallos (Top 10)"), "Usuario", rep.TopFailedPrincipals),
			topSection(p, p.pick("Fallos por acción (Top 10)", "Acciones fallidas principales (Top 10)"), "Acción", rep.TopFailedActions),
			seriesSection(p, "Tendencias por día", "Fecha", false, rep.Trends.Day),
			seriesSection(p, "Tendencias por hora", "Hora", true, rep.Trends.Hour),
			previousSection(p, rep.Summary, rep.Trends.Previous),
		)
		doc.addDecision(p, rep.LatestDecision)
		return doc, nil
	case "risk":
		rep, err := s.loadRiskReport(ctx, q)
		if err != nil {
			return exportDocument{}, err
		}
		filters := []string{"preset=" + rep.Preset}
		if rep.Instance != "" {
			filters = append(filters, "instancia="+rep.Instance)
		}
		if v := strings.TrimSpace(q.Get("timezone")); v != "" {
			filters = append(filters, "timezone="+v)
		}
		if v := strings.TrimSpace(q.Get("dba")); v != "" {
			filters = append(filters, "dba="+v)
		}
		p := presenter{pdf: pdf, rng: rep.Range}
		doc := exportDocument{kind: kind, rng: rep.Range, filters: filters, instance: rep.Instance}
		doc.add(p,
			riskSummarySection(p, rep.Total, rep.Limit, len(rep.Rows)),
			riskRowsSection(p, rep.Rows),
		)
		doc.addDecision(p, rep.LatestDecision)
		return doc, nil
	case "trends":
		rep, err := s.loadInstanceReport(ctx, q)
		if err != nil {
			return exportDocument{}, err
		}
		filters := []string{"instancia=" + rep.Instance}
		if rep.Instance == "" {
			filters = []string{"instancia=todas"}
		}
		p := presenter{pdf: pdf, rng: rep.Range}
		doc := exportDocument{kind: kind, rng: rep.Range, filters: filters, instance: rep.Instance}
		doc.add(p,
			seriesSection(p, "Tendencias por día", "Fecha", false, rep.Trends.Day),
			seriesSection(p, "Tendencias por hora", "Hora", true, rep.Trends.Hour),
			previousSection(p, rep.Summary, rep.Trends.Previous),
		)
		return doc, nil
	}
	return exportDocument{}, reportInputError{msg: "kind must be one of " + strings.Join(exportKinds, ", ")}
}

// add appends the sections. CSV starts with the metadata section; the PDF
// carries that in its header box.
func (d *exportDocument) add(p presenter, sections ...reports.Section) {
	if !p.pdf {
		d.sections = append(d.sections, metaSection(d.kind, d.rng, d.filters))
	}
	d.sections = append(d.sections, sections...)
}

func (d *exportDocument) addDecision(p presenter, dec *reportDecisionResponse) {
	if dec == nil {
		return
	}
	status := p.pick(dec.Status, reports.DecisionLabel(dec.Status))
	d.sections = append(d.sections, reports.Section{Name: "Última decisión", Header: []string{"Campo", "Valor"}, Rows: [][]string{
		{p.pick("estado", "Estado"), status},
		{p.pick("comentario", "Comentario"), dec.Comment},
		{p.pick("autor", "Autor"), dec.Author},
		{p.pick("creada", "Fecha"), p.time(dec.CreatedAt)},
	}})
}

func metaSection(kind string, rng reportRangeResponse, filters []string) reports.Section {
	sec := reports.Section{Name: "Informe", Header: []string{"Campo", "Valor"}, Rows: [][]string{
		{"tipo", kind},
		{"desde", rng.local(rng.From)},
		{"hasta", rng.local(rng.To)},
		{"periodo_anterior_desde", rng.local(rng.PreviousFrom)},
		{"periodo_anterior_hasta", rng.local(rng.PreviousTo)},
		{"zona_horaria", rng.Timezone},
	}}
	for _, f := range filters {
		sec.Rows = append(sec.Rows, []string{"filtro", f})
	}
	return sec
}

func summarySection(p presenter, sm reportSummaryResponse) reports.Section {
	return reports.Section{Name: "Resumen", Header: []string{"Métrica", "Valor"}, Rows: [][]string{
		{"Total de eventos", p.count(sm.Total)},
		{"Fallidos", p.count(sm.Failed)},
		{"Inicios de sesión correctos", p.count(sm.SuccessfulLogins)},
		{"Inicios de sesión fallidos", p.count(sm.FailedLogins)},
		{"DDL", p.count(sm.DDL)},
		{"Permisos", p.count(sm.Permission)},
		{"Administración", p.count(sm.Admin)},
		{"Primer evento", p.seen(sm.FirstSeen)},
		{"Último evento", p.seen(sm.LastSeen)},
	}}
}

func categorySection(p presenter, m map[string]int64) reports.Section {
	sec := reports.Section{Name: "Por categoría", Header: []string{"Categoría", "Eventos"}}
	for _, c := range reportCategoryNames {
		sec.Rows = append(sec.Rows, []string{p.category(c), p.count(m[c])})
	}
	return sec
}

func topSection(p presenter, name, label string, rows []reportTopResponse) reports.Section {
	sec := reports.Section{Name: name, Header: []string{label, "Eventos"}}
	for _, row := range rows {
		sec.Rows = append(sec.Rows, []string{row.Value, p.count(row.Count)})
	}
	return sec
}

func instanceSection(p presenter, rep reportPrincipalResponse) reports.Section {
	name := "Por instancia"
	if rep.ByInstanceTruncated {
		name = fmt.Sprintf("%s (truncado: %d de %d)", name, len(rep.ByInstance), rep.ByInstanceTotal)
	}
	sec := reports.Section{Name: name, Header: []string{"Instancia", "Eventos", "Fallidos", "Primero", "Último"}}
	for _, row := range rep.ByInstance {
		sec.Rows = append(sec.Rows, []string{row.InstanceID, p.count(row.Events), p.count(row.Failed), p.seen(row.FirstSeen), p.seen(row.LastSeen)})
	}
	return sec
}

func seriesSection(p presenter, name, timeLabel string, hour bool, points []reportSeriesPointResponse) reports.Section {
	header := []string{timeLabel, "Total"}
	for _, c := range reportCategoryNames {
		header = append(header, p.category(c))
	}
	sec := reports.Section{Name: name, Header: header}
	for _, point := range points {
		row := []string{p.bucket(point.T, hour), p.count(point.Total)}
		for _, c := range reportCategoryNames {
			row = append(row, p.count(point.ByCategory[c]))
		}
		sec.Rows = append(sec.Rows, row)
	}
	return sec
}

func previousSection(p presenter, current reportSummaryResponse, prev reportPreviousResponse) reports.Section {
	sec := reports.Section{Name: "Periodo anterior", Header: []string{"Métrica", "Eventos", "Cambio"}}
	sec.Rows = append(sec.Rows, []string{p.pick("total", "Total"), p.count(prev.Total), p.change(prev.Change["total"], current.Total)})
	for _, c := range reportCategoryNames {
		sec.Rows = append(sec.Rows, []string{p.category(c), p.count(prev.ByCategory[c]), p.change(prev.Change[c], current.ByCategory[c])})
	}
	return sec
}

func riskSummarySection(p presenter, total, limit, rows int) reports.Section {
	return reports.Section{Name: "Resumen de riesgo", Header: []string{"Métrica", "Valor"}, Rows: [][]string{
		{"Total de coincidencias", p.count(int64(total))},
		{"Límite de filas", p.count(int64(limit))},
		{p.pick("Filas exportadas", "Filas incluidas"), p.count(int64(rows))},
	}}
}

func riskRowsSection(p presenter, rows []riskRowResponse) reports.Section {
	sec := reports.Section{Name: p.pick("Filas de riesgo", "Actividad para revisar"),
		Header: []string{"ID", "Fecha", "Instancia", "Usuario", p.pick("Host", "Equipo"), "Objeto", "Acción", "Motivo"}}
	// The event ID is a lookup key, kept in CSV only: in the PDF it takes the
	// width the readable columns need.
	first := 0
	if p.pdf {
		first, sec.Header = 1, sec.Header[1:]
	}
	for _, row := range rows {
		cells := []string{row.EventID, p.time(row.OccurredAt), row.InstanceID, row.Principal, row.ClientHost,
			row.ObjectName, row.Action, p.pick(row.Reason, reports.ReasonLabel(row.Reason))}
		sec.Rows = append(sec.Rows, cells[first:])
	}
	return sec
}
