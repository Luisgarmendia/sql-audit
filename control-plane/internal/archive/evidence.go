package archive

import (
	"archive/zip"
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"sort"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// EvidenceFormat is the format string of signed evidence package manifests.
const EvidenceFormat = "sqlaudit-evidence-v1"

// EvidenceManifest is the signed metadata of one evidence package.
type EvidenceManifest struct {
	Format          string            `json:"format"`
	Kind            string            `json:"kind"`
	GeneratedAt     string            `json:"generated_at"`
	EventCount      int               `json:"event_count"`
	FirstEventID    string            `json:"first_event_id"`
	LastEventID     string            `json:"last_event_id"`
	EventsSHA256    string            `json:"events_sha256"`
	IncidentID      string            `json:"incident_id,omitempty"`
	Filters         map[string]string `json:"filters,omitempty"`
	KeyID           string            `json:"key_id"`
	ControldVersion string            `json:"controld_version"`
}

// EvidenceParams describes one evidence package build.
type EvidenceParams struct {
	Key          *Key
	Version      string
	Now          time.Time
	Kind         string // "incident" or "range"
	IncidentID   string
	Filters      map[string]string
	IncidentJSON []byte // exact incident.json bytes for incident packages
	Events       []store.Event
}

type evidenceRecord struct {
	ID              string  `json:"id"`
	OccurredAt      string  `json:"occurred_at"`
	ReceivedAt      string  `json:"received_at"`
	InstanceID      string  `json:"instance_id"`
	DatabaseName    *string `json:"database_name"`
	Engine          string  `json:"engine"`
	Category        string  `json:"category"`
	Action          string  `json:"action"`
	Principal       string  `json:"principal"`
	ClientHost      *string `json:"client_host"`
	ObjectName      *string `json:"object_name"`
	Success         bool    `json:"success"`
	Severity        string  `json:"severity"`
	SessionID       string  `json:"session_id"`
	SequenceNo      uint64  `json:"sequence_no"`
	Raw             any     `json:"raw"`
	ApplicationName *string `json:"application_name"`
	Statement       *string `json:"statement"`
}

func evidenceRawObject(raw string) any {
	var v any
	dec := json.NewDecoder(bytes.NewBufferString(raw))
	dec.UseNumber()
	if err := dec.Decode(&v); err == nil && v != nil {
		return v
	}
	return raw
}

func toEvidenceRecord(e store.Event) evidenceRecord {
	return evidenceRecord{
		ID: e.ID, OccurredAt: e.OccurredAt.UTC().Format(eventTimeLayout), ReceivedAt: e.ReceivedAt.UTC().Format(eventTimeLayout),
		InstanceID: e.InstanceID, DatabaseName: e.DatabaseName, Engine: e.Engine, Category: e.Category, Action: e.Action,
		Principal: e.Principal, ClientHost: e.ClientHost, ObjectName: e.ObjectName, Success: e.Success, Severity: e.Severity,
		SessionID: e.SessionID, SequenceNo: e.SequenceNo, Raw: evidenceRawObject(e.Raw),
		ApplicationName: e.ApplicationName, Statement: e.Statement,
	}
}

// BuildEvidence creates a self-verifying ZIP evidence package. Events are
// ordered chronologically by occurred_at then sequence_no regardless of the
// order supplied. manifest.sig is the raw Ed25519 signature over the exact
// manifest.json bytes.
func BuildEvidence(p EvidenceParams) ([]byte, EvidenceManifest, error) {
	if p.Key == nil {
		return nil, EvidenceManifest{}, errors.New("evidence package: signing key is required")
	}
	if p.Kind != "incident" && p.Kind != "range" {
		return nil, EvidenceManifest{}, fmt.Errorf("evidence package: unknown kind %q", p.Kind)
	}
	if p.Kind == "incident" && p.IncidentID == "" {
		return nil, EvidenceManifest{}, errors.New("evidence package: incident_id is required for incident kind")
	}
	events := append([]store.Event(nil), p.Events...)
	sort.SliceStable(events, func(i, j int) bool {
		if !events[i].OccurredAt.Equal(events[j].OccurredAt) {
			return events[i].OccurredAt.Before(events[j].OccurredAt)
		}
		if events[i].SequenceNo != events[j].SequenceNo {
			return events[i].SequenceNo < events[j].SequenceNo
		}
		return events[i].ID < events[j].ID
	})

	var eventsBuf bytes.Buffer
	enc := json.NewEncoder(&eventsBuf)
	enc.SetEscapeHTML(false)
	m := EvidenceManifest{
		Format: EvidenceFormat, Kind: p.Kind, GeneratedAt: p.Now.UTC().Format(time.RFC3339),
		IncidentID: p.IncidentID, KeyID: p.Key.ID, ControldVersion: p.Version,
	}
	if p.Kind == "range" {
		m.Filters = map[string]string{}
		for k, v := range p.Filters {
			if v != "" {
				m.Filters[k] = v
			}
		}
	}
	for i, e := range events {
		if err := enc.Encode(toEvidenceRecord(e)); err != nil {
			return nil, EvidenceManifest{}, fmt.Errorf("encode evidence event %s: %w", e.ID, err)
		}
		if i == 0 {
			m.FirstEventID = e.ID
		}
		m.LastEventID = e.ID
		m.EventCount++
	}
	sum := sha256.Sum256(eventsBuf.Bytes())
	m.EventsSHA256 = hex.EncodeToString(sum[:])
	manBytes, err := json.MarshalIndent(m, "", "  ")
	if err != nil {
		return nil, EvidenceManifest{}, fmt.Errorf("encode evidence manifest: %w", err)
	}
	manBytes = append(manBytes, '\n')

	var out bytes.Buffer
	zw := zip.NewWriter(&out)
	writeEntry := func(name string, data []byte) error {
		w, err := zw.Create(name)
		if err != nil {
			return err
		}
		_, err = w.Write(data)
		return err
	}
	if err := writeEntry("events.jsonl", eventsBuf.Bytes()); err != nil {
		return nil, EvidenceManifest{}, fmt.Errorf("write evidence events: %w", err)
	}
	if p.Kind == "incident" {
		if err := writeEntry("incident.json", p.IncidentJSON); err != nil {
			return nil, EvidenceManifest{}, fmt.Errorf("write incident.json: %w", err)
		}
	}
	if err := writeEntry("manifest.json", manBytes); err != nil {
		return nil, EvidenceManifest{}, fmt.Errorf("write evidence manifest: %w", err)
	}
	if err := writeEntry("manifest.sig", p.Key.Sign(manBytes)); err != nil {
		return nil, EvidenceManifest{}, fmt.Errorf("write evidence signature: %w", err)
	}
	if err := zw.Close(); err != nil {
		return nil, EvidenceManifest{}, fmt.Errorf("close evidence zip: %w", err)
	}
	return out.Bytes(), m, nil
}

// VerifyEvidenceBytes verifies a complete evidence package against pub: the
// detached manifest signature, key id, format, events SHA-256, event count and
// first/last event ids.
func VerifyEvidenceBytes(data []byte, pub ed25519.PublicKey) (EvidenceManifest, error) {
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return EvidenceManifest{}, fmt.Errorf("open evidence package: %w", err)
	}
	allowedEntries := map[string]bool{"events.jsonl": true, "manifest.json": true, "manifest.sig": true, "incident.json": true}
	entries := map[string][]byte{}
	for _, f := range zr.File {
		if !allowedEntries[f.Name] {
			return EvidenceManifest{}, fmt.Errorf("evidence package has unexpected entry %q", f.Name)
		}
		if _, dup := entries[f.Name]; dup {
			return EvidenceManifest{}, fmt.Errorf("evidence package has duplicate entry %q", f.Name)
		}
		rc, err := f.Open()
		if err != nil {
			return EvidenceManifest{}, fmt.Errorf("open %s: %w", f.Name, err)
		}
		b, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			return EvidenceManifest{}, fmt.Errorf("read %s: %w", f.Name, err)
		}
		entries[f.Name] = b
	}
	manBytes, ok := entries["manifest.json"]
	if !ok {
		return EvidenceManifest{}, errors.New("evidence package is missing manifest.json")
	}
	sig, ok := entries["manifest.sig"]
	if !ok {
		return EvidenceManifest{}, errors.New("evidence package is missing manifest.sig")
	}
	eventsBytes, ok := entries["events.jsonl"]
	if !ok {
		return EvidenceManifest{}, errors.New("evidence package is missing events.jsonl")
	}
	if !ed25519.Verify(pub, manBytes, sig) {
		return EvidenceManifest{}, errors.New("manifest signature is invalid")
	}
	var m EvidenceManifest
	if err := json.Unmarshal(manBytes, &m); err != nil {
		return EvidenceManifest{}, fmt.Errorf("parse manifest: %w", err)
	}
	if m.Format != EvidenceFormat {
		return EvidenceManifest{}, fmt.Errorf("manifest format is %q, want %q", m.Format, EvidenceFormat)
	}
	if m.Kind != "incident" && m.Kind != "range" {
		return EvidenceManifest{}, fmt.Errorf("manifest kind is %q, want incident or range", m.Kind)
	}
	if m.Kind == "range" {
		if _, ok := entries["incident.json"]; ok {
			return EvidenceManifest{}, errors.New("range evidence package has unexpected entry \"incident.json\"")
		}
	}
	if m.KeyID != KeyID(pub) {
		return EvidenceManifest{}, fmt.Errorf("manifest key id %q does not match the verification key", m.KeyID)
	}
	if m.Kind == "incident" {
		if _, ok := entries["incident.json"]; !ok {
			return EvidenceManifest{}, errors.New("incident evidence package is missing incident.json")
		}
	}
	sum := sha256.Sum256(eventsBytes)
	if got := hex.EncodeToString(sum[:]); got != m.EventsSHA256 {
		return EvidenceManifest{}, fmt.Errorf("events sha256 is %s, manifest says %s", got, m.EventsSHA256)
	}
	count := 0
	first, last := "", ""
	for _, line := range bytes.Split(eventsBytes, []byte{'\n'}) {
		if len(bytes.TrimSpace(line)) == 0 {
			continue
		}
		var rec struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(line, &rec); err != nil {
			return EvidenceManifest{}, fmt.Errorf("parse events.jsonl line %d: %w", count+1, err)
		}
		if count == 0 {
			first = rec.ID
		}
		last = rec.ID
		count++
	}
	if count != m.EventCount {
		return EvidenceManifest{}, fmt.Errorf("events.jsonl has %d records, manifest says %d", count, m.EventCount)
	}
	if first != m.FirstEventID {
		return EvidenceManifest{}, fmt.Errorf("first event id is %q, manifest says %q", first, m.FirstEventID)
	}
	if last != m.LastEventID {
		return EvidenceManifest{}, fmt.Errorf("last event id is %q, manifest says %q", last, m.LastEventID)
	}
	return m, nil
}

// VerifyEvidenceFile reads and verifies an evidence ZIP file against pub.
func VerifyEvidenceFile(path string, pub ed25519.PublicKey) (EvidenceManifest, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return EvidenceManifest{}, fmt.Errorf("read evidence package: %w", err)
	}
	return VerifyEvidenceBytes(data, pub)
}
