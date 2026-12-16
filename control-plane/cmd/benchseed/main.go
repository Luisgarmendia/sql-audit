// Command benchseed generates a temporary audit database with a large number of
// events and prints query timings for the store API and representative raw SQL
// aggregations. It is a development benchmark tool, not part of the product.
package main

import (
	"context"
	"database/sql"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const timeLayout = "2006-01-02T15:04:05.000000000Z"

func main() {
	n := flag.Int("n", 250000, "number of events to seed")
	days := flag.Int("days", 30, "number of days the events span")
	runs := flag.Int("runs", 3, "number of timed runs per query (best reported)")
	flag.Parse()
	if *n < 1 || *days < 1 || *runs < 1 {
		fmt.Fprintln(os.Stderr, "n, days and runs must be positive")
		os.Exit(2)
	}

	dir, err := os.MkdirTemp("", "sql-audit-benchseed-")
	if err != nil {
		fmt.Fprintf(os.Stderr, "create temp dir: %v\n", err)
		os.Exit(1)
	}
	defer func() { _ = os.RemoveAll(dir) }()
	path := filepath.Join(dir, "audit.db")

	st, err := store.Open(path)
	if err != nil {
		fmt.Fprintf(os.Stderr, "open store: %v\n", err)
		os.Exit(1)
	}
	if err := st.Close(); err != nil {
		fmt.Fprintf(os.Stderr, "close store after migrate: %v\n", err)
		os.Exit(1)
	}

	end := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	start := end.Add(-time.Duration(*days) * 24 * time.Hour)
	seedStart := time.Now()
	if err := seed(path, *n, start, end); err != nil {
		fmt.Fprintf(os.Stderr, "seed: %v\n", err)
		os.Exit(1)
	}
	seedDur := time.Since(seedStart)

	st, err = store.Open(path)
	if err != nil {
		fmt.Fprintf(os.Stderr, "reopen store: %v\n", err)
		os.Exit(1)
	}
	defer func() { _ = st.Close() }()

	raw, err := sql.Open("sqlite", path+"?_pragma=busy_timeout(15000)")
	if err != nil {
		fmt.Fprintf(os.Stderr, "open raw sqlite: %v\n", err)
		os.Exit(1)
	}
	defer raw.Close()

	fmt.Printf("seeded %d events over %d days (%.3fs)\n", *n, *days, seedDur.Seconds())
	fmt.Printf("timings (best of %d):\n", *runs)

	ctx := context.Background()
	measure(*runs, "QueryEvents first page global", func() error {
		evs, total, err := st.QueryEvents(ctx, store.EventFilter{Limit: 50})
		if err != nil {
			return err
		}
		if len(evs) != 50 || total != *n {
			return fmt.Errorf("got len=%d total=%d, want len=50 total=%d", len(evs), total, *n)
		}
		return nil
	})
	measure(*runs, "QueryEvents instance+category", func() error {
		evs, total, err := st.QueryEvents(ctx, store.EventFilter{InstanceID: "inst-1", Category: "login", Limit: 50})
		if err != nil {
			return err
		}
		if len(evs) == 0 || total <= 0 {
			return fmt.Errorf("got len=%d total=%d, want rows", len(evs), total)
		}
		return nil
	})
	measure(*runs, "QueryEvents q search", func() error {
		evs, total, err := st.QueryEvents(ctx, store.EventFilter{Query: "svc_backup", Limit: 50})
		if err != nil {
			return err
		}
		if len(evs) == 0 || total <= 0 {
			return fmt.Errorf("got len=%d total=%d, want rows", len(evs), total)
		}
		return nil
	})
	measure(*runs, "EventByID", func() error {
		e, err := st.EventByID(ctx, fmt.Sprintf("evt-%d", *n/2))
		if err != nil {
			return err
		}
		if e.ID == "" {
			return fmt.Errorf("empty event id")
		}
		return nil
	})

	// The dashboard defaults to the 24h range for its hourly series.
	dashboardStart := end.Add(-24 * time.Hour)
	from, to := dashboardStart.Format(timeLayout), end.Format(timeLayout)
	measure(*runs, "raw hourly GROUP BY (24h)", func() error {
		rows, err := raw.QueryContext(ctx, `SELECT substr(occurred_at, 1, 13), category, success, COUNT(*)
			FROM audit_events WHERE occurred_at >= ? AND occurred_at < ? GROUP BY 1, 2, 3`, from, to)
		if err != nil {
			return err
		}
		defer rows.Close()
		var groups int
		for rows.Next() {
			var hour, category string
			var success bool
			var count int64
			if err := rows.Scan(&hour, &category, &success, &count); err != nil {
				return err
			}
			groups++
		}
		if err := rows.Err(); err != nil {
			return err
		}
		if groups == 0 {
			return fmt.Errorf("hourly aggregation returned no groups")
		}
		return nil
	})
	measure(*runs, "raw top failed principals (24h)", func() error {
		rows, err := raw.QueryContext(ctx, `SELECT principal, COUNT(*) AS n, MAX(occurred_at)
			FROM audit_events WHERE occurred_at >= ? AND occurred_at < ? AND success = 0
			AND principal IS NOT NULL AND principal <> '' GROUP BY principal ORDER BY n DESC, principal LIMIT 10`, from, to)
		if err != nil {
			return err
		}
		defer rows.Close()
		var rowsRead int
		for rows.Next() {
			var principal, last string
			var count int64
			if err := rows.Scan(&principal, &count, &last); err != nil {
				return err
			}
			rowsRead++
		}
		if err := rows.Err(); err != nil {
			return err
		}
		if rowsRead == 0 {
			return fmt.Errorf("top failed principals returned no rows")
		}
		return nil
	})
	measure(*runs, "raw count instance+category", func() error {
		var count int64
		if err := raw.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events WHERE instance_id = ? AND category = ?`,
			"inst-1", "login").Scan(&count); err != nil {
			return err
		}
		if count == 0 {
			return fmt.Errorf("count returned 0")
		}
		return nil
	})
}

func measure(runs int, name string, fn func() error) {
	var best time.Duration
	for i := 0; i < runs; i++ {
		start := time.Now()
		if err := fn(); err != nil {
			fmt.Fprintf(os.Stderr, "%s: %v\n", name, err)
			os.Exit(1)
		}
		d := time.Since(start)
		if i == 0 || d < best {
			best = d
		}
	}
	fmt.Printf("%-34s %s\n", name, best.Round(time.Microsecond))
}

func seed(path string, n int, start, end time.Time) error {
	db, err := sql.Open("sqlite", path+"?_pragma=busy_timeout(15000)")
	if err != nil {
		return fmt.Errorf("open raw sqlite: %w", err)
	}
	defer db.Close()
	tx, err := db.Begin()
	if err != nil {
		return fmt.Errorf("begin seed tx: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	stmt, err := tx.Prepare(`INSERT INTO audit_events
		(id, occurred_at, received_at, instance_id, database_name, engine, category, action,
		 principal, client_host, object_name, success, severity, session_id, sequence_no, raw, application_name)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`)
	if err != nil {
		return fmt.Errorf("prepare seed insert: %w", err)
	}
	defer stmt.Close()

	categories := []string{"login", "ddl", "dml", "permission", "admin"}
	actions := map[string][]string{
		"login":      {"LOGIN_SUCCESS", "LOGIN_FAILED"},
		"ddl":        {"CREATE_TABLE", "ALTER_TABLE", "DROP_TABLE"},
		"dml":        {"SELECT", "INSERT", "UPDATE", "DELETE"},
		"permission": {"GRANT", "DENY", "REVOKE"},
		"admin":      {"ADD_LOGIN", "CHANGE_CONFIG"},
	}
	principals := []string{"sa", "alice", "bob", "svc_backup", "app_user", "dbadmin", "report_user", "etl"}
	databases := []string{"db1", "db2", "db3", "db4", "db5"}
	hosts := []string{"10.0.0.10", "10.0.0.11", "10.0.1.20", "10.0.2.30", "10.0.3.40"}
	apps := []string{"SSMS", "sqlcmd", "Power BI Gateway", "etl-runner", ""}

	span := end.Sub(start)
	for i := 0; i < n; i++ {
		instance := "inst-1"
		seq := uint64(i/2 + 1)
		if i%2 == 1 {
			instance = "inst-2"
		}
		category := categories[i%len(categories)]
		categoryActions := actions[category]
		action := categoryActions[(i/len(categories))%len(categoryActions)]
		success := i%5 != 0
		principal := principals[(i*7+i/13)%len(principals)]
		host := hosts[(i*3+i/17)%len(hosts)]
		var dbName *string
		if i%10 != 0 {
			v := databases[(i*5+i/29)%len(databases)]
			dbName = &v
		}
		var appName *string
		if app := apps[(i*11+i/23)%len(apps)]; app != "" {
			appName = &app
		}
		severity := "info"
		if !success {
			severity = "high"
		}
		occurred := start.Add(time.Duration(float64(span) * float64(i) / float64(n)))
		received := occurred.Add(time.Second)
		id := fmt.Sprintf("evt-%d", i)
		raw := fmt.Sprintf(`{"bench":true,"i":%d}`, i)
		objectName := fmt.Sprintf("dbo.object_%d", i%100)
		if _, err := stmt.Exec(id, occurred.Format(timeLayout), received.Format(timeLayout),
			instance, dbName, "sql_server", category, action, principal, host, objectName,
			success, severity, fmt.Sprintf("sess-%d", i%500), int64(seq), raw, appName); err != nil {
			return fmt.Errorf("seed event %d: %w", i, err)
		}
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("commit seed tx: %w", err)
	}
	return nil
}
