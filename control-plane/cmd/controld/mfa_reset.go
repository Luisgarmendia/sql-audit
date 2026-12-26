package main

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"path/filepath"

	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/svc"
)

// mfaResetCommand implements `controld mfa-reset --username <username>`: it
// deletes the TOTP MFA enrollment of a directory user so the account can log
// in with its password again. It is idempotent and needs no master key.
func mfaResetCommand(args []string, out io.Writer, getenv func(string) string) error {
	fs := flag.NewFlagSet("mfa-reset", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	dataDirDefault := getenv("CONTROLD_DATA_DIR")
	if dataDirDefault == "" {
		dataDirDefault = svc.DefaultDataDir()
	}
	username := fs.String("username", "", "directory username whose MFA enrollment is deleted (required)")
	dataDir := fs.String("data-dir", dataDirDefault, "data directory (env CONTROLD_DATA_DIR; default: the service data directory)")
	dbPath := fs.String("db-path", getenv("CONTROLD_DB_PATH"),
		"database of the daemon (env CONTROLD_DB_PATH; default <data-dir>/controld.db)")
	if err := fs.Parse(args); err != nil {
		return err
	}
	if fs.NArg() > 0 {
		return fmt.Errorf("unexpected argument %q", fs.Arg(0))
	}
	name := auth.MFAIdentity(*username)
	if name == "" {
		return errors.New("--username is required")
	}
	if *dbPath == "" {
		*dbPath = filepath.Join(*dataDir, "controld.db")
	}
	st, err := store.OpenExisting(*dbPath)
	if err != nil {
		return fmt.Errorf("open store (is --data-dir/--db-path the daemon's?): %w", err)
	}
	defer func() { _ = st.Close() }()
	deleted, err := st.DeleteMFAEnrollment(context.Background(), name)
	if err != nil {
		return fmt.Errorf("delete mfa enrollment: %w", err)
	}
	if deleted {
		fmt.Fprintf(out, "MFA reset for %s\n", name)
	} else {
		fmt.Fprintf(out, "MFA reset for %s (no enrollment found)\n", name)
	}
	return nil
}
