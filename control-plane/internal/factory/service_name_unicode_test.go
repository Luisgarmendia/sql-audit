package factory

import "testing"

// Non-ASCII ids are not valid instance ids (validateID), but ServiceSuffix is
// the shared definition and must still be safe and agree with the Rust agent.
func TestServiceSuffixNonASCII(t *testing.T) {
	got, err := ServiceSuffix("ñandú-1")
	if err != nil || got != "_and_-1-0091b119" {
		t.Fatalf("ServiceSuffix = %q, %v", got, err)
	}
}
