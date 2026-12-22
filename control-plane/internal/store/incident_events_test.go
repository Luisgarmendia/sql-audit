package store

import (
	"context"
	"testing"
	"time"
)

func TestIncidentScopeRejectsUnknownGroupFields(t *testing.T) {
	s := openAlarmStore(t)
	at := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	for _, key := range []string{`{"statement":"x"}`, `{"principal":"a" OR 1=1}`, `not json`} {
		sc := IncidentScope{Rule: AlarmRule{GroupBy: []string{"principal"}}, GroupKey: key, From: at, To: at.Add(time.Hour)}
		if _, _, err := s.IncidentEvents(context.Background(), sc, 10, 0); err == nil {
			t.Errorf("IncidentEvents(%s) accepted the group key", key)
		}
		if _, err := s.IncidentBreakdown(context.Background(), sc); err == nil {
			t.Errorf("IncidentBreakdown(%s) accepted the group key", key)
		}
	}
}
