package api

import (
	"bytes"
	"context"
	"fmt"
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
	sections []reports.Section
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

func (d exportDocument) rangeLines() []string {
	return []string{
		"Rango: " + d.rng.local(d.rng.From) + " - " + d.rng.local(d.rng.To) + " (" + d.rng.Timezone + ")",
		"Periodo anterior: " + d.rng.local(d.rng.PreviousFrom) + " - " + d.rng.local(d.rng.PreviousTo),
	}
}

func (d exportDocument) filtersLine() string {
	if len(d.filters) == 0 {
		return "Filtros: ninguno"
	}
	return "Filtros: " + strings.Join(d.filters, "; ")
}

// render serialises the document and returns its content type.
func (d exportDocument) render(format string, buf *bytes.Buffer) (string, error) {
	switch format {
	case "csv":
		return "text/csv; charset=utf-8", reports.WriteCSV(buf, d.sections)
	case "pdf":
		subtitle := append(d.rangeLines(), d.filtersLine())
		doc := reports.PDFDocument{Title: "SQL Audit · Informe " + d.kind, Subtitle: subtitle, Sections: d.sections}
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
	doc, err := s.buildExport(r.Context(), kind, filters)
	if err != nil {
		s.writeReportError(w, err, "report export failed")
		return
	}
	var buf bytes.Buffer
	contentType, err := doc.render(format, &buf)
	if err != nil {
		s.internalError(w, "report export failed", err)
		return
	}
	w.Header().Set("Content-Type", contentType)
	w.Header().Set("Content-Disposition", fmt.Sprintf(`attachment; filename="%s-%s-%s.%s"`, kind, doc.rng.fileDay(doc.rng.From), doc.rng.fileDay(doc.rng.To), format))
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(buf.Bytes())
}

// buildExport loads the report behind kind with the report's own filters and
// turns its response into the export sections.
func (s *server) buildExport(ctx context.Context, kind string, q url.Values) (exportDocument, error) {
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
		doc := exportDocument{kind: kind, rng: rep.Range, filters: filters}
		doc.sections = append(doc.sections,
			metaSection(kind, rep.Range, filters),
			summarySection(rep.Range, rep.Summary),
			categorySection(rep.Summary.ByCategory),
			topSection("Acciones principales (Top 10)", "Acción", rep.TopActions),
			topSection("Objetos principales (Top 10)", "Objeto", rep.TopObjects),
			topSection("Bases de datos principales (Top 10)", "Base de datos", rep.TopDatabases),
			topSection("Hosts de cliente principales (Top 10)", "Host", rep.TopClientHosts),
			instanceSection(rep),
			seriesSection("Tendencias por día", "Fecha", rep.Trends.Day),
			seriesSection("Tendencias por hora", "Hora", rep.Trends.Hour),
			previousSection(rep.Trends.Previous),
		)
		if dec := decisionSection(rep.Range, rep.LatestDecision); dec != nil {
			doc.sections = append(doc.sections, *dec)
		}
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
		doc := exportDocument{kind: kind, rng: rep.Range, filters: filters}
		doc.sections = append(doc.sections,
			metaSection(kind, rep.Range, filters),
			summarySection(rep.Range, rep.Summary),
			categorySection(rep.Summary.ByCategory),
			topSection("Principales usuarios (Top 10)", "Usuario", rep.TopPrincipals),
			topSection("Objetos principales (Top 10)", "Objeto", rep.TopObjects),
			topSection("Fallos por usuario (Top 10)", "Usuario", rep.TopFailedPrincipals),
			topSection("Fallos por acción (Top 10)", "Acción", rep.TopFailedActions),
			seriesSection("Tendencias por día", "Fecha", rep.Trends.Day),
			seriesSection("Tendencias por hora", "Hora", rep.Trends.Hour),
			previousSection(rep.Trends.Previous),
		)
		if dec := decisionSection(rep.Range, rep.LatestDecision); dec != nil {
			doc.sections = append(doc.sections, *dec)
		}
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
		doc := exportDocument{kind: kind, rng: rep.Range, filters: filters}
		doc.sections = append(doc.sections,
			metaSection(kind, rep.Range, filters),
			riskSummarySection(rep.Total, rep.Limit, len(rep.Rows)),
			riskRowsSection(rep.Range, rep.Rows),
		)
		if dec := decisionSection(rep.Range, rep.LatestDecision); dec != nil {
			doc.sections = append(doc.sections, *dec)
		}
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
		doc := exportDocument{kind: kind, rng: rep.Range, filters: filters}
		doc.sections = append(doc.sections,
			metaSection(kind, rep.Range, filters),
			seriesSection("Tendencias por día", "Fecha", rep.Trends.Day),
			seriesSection("Tendencias por hora", "Hora", rep.Trends.Hour),
			previousSection(rep.Trends.Previous),
		)
		return doc, nil
	}
	return exportDocument{}, reportInputError{msg: "kind must be one of " + strings.Join(exportKinds, ", ")}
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

func summarySection(rng reportRangeResponse, sm reportSummaryResponse) reports.Section {
	return reports.Section{Name: "Resumen", Header: []string{"Métrica", "Valor"}, Rows: [][]string{
		{"Total de eventos", reports.Int(sm.Total)},
		{"Fallidos", reports.Int(sm.Failed)},
		{"Inicios de sesión correctos", reports.Int(sm.SuccessfulLogins)},
		{"Inicios de sesión fallidos", reports.Int(sm.FailedLogins)},
		{"DDL", reports.Int(sm.DDL)},
		{"Permisos", reports.Int(sm.Permission)},
		{"Administración", reports.Int(sm.Admin)},
		{"Primer evento", rng.localPtr(sm.FirstSeen)},
		{"Último evento", rng.localPtr(sm.LastSeen)},
	}}
}

func categorySection(m map[string]int64) reports.Section {
	sec := reports.Section{Name: "Por categoría", Header: []string{"Categoría", "Eventos"}}
	for _, c := range reportCategoryNames {
		sec.Rows = append(sec.Rows, []string{c, reports.Int(m[c])})
	}
	return sec
}

func topSection(name, label string, rows []reportTopResponse) reports.Section {
	sec := reports.Section{Name: name, Header: []string{label, "Eventos"}}
	for _, row := range rows {
		sec.Rows = append(sec.Rows, []string{row.Value, reports.Int(row.Count)})
	}
	return sec
}

func instanceSection(rep reportPrincipalResponse) reports.Section {
	name := "Por instancia"
	if rep.ByInstanceTruncated {
		name = fmt.Sprintf("%s (truncado: %d de %d)", name, len(rep.ByInstance), rep.ByInstanceTotal)
	}
	sec := reports.Section{Name: name, Header: []string{"Instancia", "Eventos", "Fallidos", "Primero", "Último"}}
	for _, row := range rep.ByInstance {
		sec.Rows = append(sec.Rows, []string{row.InstanceID, reports.Int(row.Events), reports.Int(row.Failed), rep.Range.localPtr(row.FirstSeen), rep.Range.localPtr(row.LastSeen)})
	}
	return sec
}

func seriesSection(name, timeLabel string, points []reportSeriesPointResponse) reports.Section {
	header := append([]string{timeLabel, "Total"}, reportCategoryNames...)
	sec := reports.Section{Name: name, Header: header}
	for _, p := range points {
		row := []string{p.T, reports.Int(p.Total)}
		for _, c := range reportCategoryNames {
			row = append(row, reports.Int(p.ByCategory[c]))
		}
		sec.Rows = append(sec.Rows, row)
	}
	return sec
}

func previousSection(p reportPreviousResponse) reports.Section {
	sec := reports.Section{Name: "Periodo anterior", Header: []string{"Métrica", "Eventos", "Cambio"}}
	sec.Rows = append(sec.Rows, []string{"total", reports.Int(p.Total), reports.Percent(p.Change["total"])})
	for _, c := range reportCategoryNames {
		sec.Rows = append(sec.Rows, []string{c, reports.Int(p.ByCategory[c]), reports.Percent(p.Change[c])})
	}
	return sec
}

func riskSummarySection(total, limit, rows int) reports.Section {
	return reports.Section{Name: "Resumen de riesgo", Header: []string{"Métrica", "Valor"}, Rows: [][]string{
		{"Total de coincidencias", reports.Int(int64(total))},
		{"Límite de filas", reports.Int(int64(limit))},
		{"Filas exportadas", reports.Int(int64(rows))},
	}}
}

func riskRowsSection(rng reportRangeResponse, rows []riskRowResponse) reports.Section {
	sec := reports.Section{Name: "Filas de riesgo", Header: []string{"ID", "Fecha", "Instancia", "Usuario", "Host", "Objeto", "Acción", "Motivo"}}
	for _, row := range rows {
		sec.Rows = append(sec.Rows, []string{row.EventID, rng.local(row.OccurredAt), row.InstanceID, row.Principal, row.ClientHost, row.ObjectName, row.Action, row.Reason})
	}
	return sec
}

func decisionSection(rng reportRangeResponse, d *reportDecisionResponse) *reports.Section {
	if d == nil {
		return nil
	}
	return &reports.Section{Name: "Última decisión", Header: []string{"Campo", "Valor"}, Rows: [][]string{
		{"estado", d.Status},
		{"comentario", d.Comment},
		{"autor", d.Author},
		{"creada", rng.local(d.CreatedAt)},
	}}
}
