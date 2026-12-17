//go:build !windows

package config

// platformProtector is nil off Windows: the key stays a 0600 plain file.
func platformProtector() protector { return nil }
