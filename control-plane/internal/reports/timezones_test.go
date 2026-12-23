package reports

import (
	"archive/zip"
	"go/build"
	"path/filepath"
	"slices"
	"testing"
	"time"
)

func TestTimeZoneNames(t *testing.T) {
	// time/tzdata is generated from this archive of the Go distribution.
	// LoadLocation alone could answer from the host's zone files instead.
	data, err := zip.OpenReader(filepath.Join(build.Default.GOROOT, "lib", "time", "zoneinfo.zip"))
	if err != nil {
		t.Fatal(err)
	}
	defer data.Close()
	embedded := map[string]bool{}
	for _, f := range data.File {
		embedded[f.Name] = true
	}

	names := TimeZoneNames(DefaultTimezone)
	if !slices.IsSorted(names) || len(slices.Compact(slices.Clone(names))) != len(names) {
		t.Fatal("names are not sorted and unique")
	}
	// 418 zone.tab names and UTC.
	if len(names) != 419 {
		t.Errorf("names = %d, want 419", len(names))
	}
	for _, want := range []string{DefaultTimezone, "UTC", "Europe/Kyiv", "Asia/Kolkata", "America/Argentina/Salta"} {
		if !slices.Contains(names, want) {
			t.Errorf("%s is missing", want)
		}
	}
	for _, alias := range []string{"Asia/Calcutta", "Europe/Kiev", "US/Eastern", "Etc/UTC", "Etc/GMT+6"} {
		if slices.Contains(names, alias) {
			t.Errorf("%s is listed", alias)
		}
	}
	for _, name := range names {
		if !embedded[name] {
			t.Errorf("%s is not in the embedded zone data", name)
		}
		if _, err := time.LoadLocation(name); err != nil {
			t.Errorf("load %s: %v", name, err)
		}
	}

	if got := TimeZoneNames("Asia/Calcutta"); len(got) != 420 || !slices.IsSorted(got) || !slices.Contains(got, "Asia/Calcutta") {
		t.Errorf("with a saved alias: %d names", len(got))
	}
	if got := TimeZoneNames(DefaultTimezone); len(got) != 419 {
		t.Errorf("an added alias stayed in the list: %d names", len(got))
	}
}
