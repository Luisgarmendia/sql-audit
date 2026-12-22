package update

import (
	"bytes"
	"context"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"
	"time"
)

const testInstallerName = "sqlaudit-platform-setup-1.2.4.exe"

func testInstaller(srv *httptest.Server) Installer {
	return Installer{Version: "1.2.4", Name: testInstallerName, URL: srv.URL + "/" + testInstallerName}
}

func newInstallerServer(t *testing.T, h http.HandlerFunc) *httptest.Server {
	t.Helper()
	srv := httptest.NewTLSServer(h)
	t.Cleanup(srv.Close)
	return srv
}

func TestInstallerAsset(t *testing.T) {
	const source = "https://github.com/o/r/releases/download/v1.2.4/" + testInstallerName
	valid := Status{LatestVersion: "1.2.4", Installer: testInstallerName, InstallerURL: source}
	with := func(f func(*Status)) Status {
		st := valid
		f(&st)
		return st
	}
	tests := []struct {
		name    string
		current string
		status  Status
		want    bool
	}{
		{name: "newer platform installer", current: "1.2.3", status: valid, want: true},
		{name: "leading v on current", current: "v1.2.3", status: valid, want: true},
		{name: "same version", current: "1.2.4", status: valid},
		{name: "older release", current: "1.2.5", status: valid},
		{name: "dev current", current: "dev", status: valid},
		{name: "check error", current: "1.2.3", status: with(func(st *Status) { st.Err = "verify failed" })},
		{name: "no installer", current: "1.2.3", status: with(func(st *Status) { st.Installer = "" })},
		{name: "wrong prefix", current: "1.2.3", status: with(func(st *Status) { st.Installer = "setup-1.2.4.exe" })},
		{name: "wrong suffix", current: "1.2.3", status: with(func(st *Status) { st.Installer = "sqlaudit-platform-setup-1.2.4.msi" })},
		{name: "path separator", current: "1.2.3", status: with(func(st *Status) { st.Installer = "sqlaudit-platform-setup-../x.exe" })},
		{name: "header injection", current: "1.2.3", status: with(func(st *Status) { st.Installer = `sqlaudit-platform-setup-".exe` })},
		{name: "no url", current: "1.2.3", status: with(func(st *Status) { st.InstallerURL = "  " })},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, ok := InstallerAsset(tt.current, tt.status)
			if ok != tt.want {
				t.Fatalf("InstallerAsset = %+v, %v; want ok %v", got, ok, tt.want)
			}
			if !ok {
				if got != (Installer{}) {
					t.Fatalf("InstallerAsset = %+v on rejection, want zero", got)
				}
				return
			}
			if got.Name != tt.status.Installer || got.URL != tt.status.InstallerURL || got.Version != tt.status.LatestVersion {
				t.Fatalf("InstallerAsset = %+v, want name %q url %q version %q", got, tt.status.Installer, tt.status.InstallerURL, tt.status.LatestVersion)
			}
		})
	}
}

func TestDownloaderStreamsInstaller(t *testing.T) {
	want := bytes.Repeat([]byte{0x4d, 0x5a, 0x00, 0xff}, 4096)
	var gotMethod, gotPath string
	srv := newInstallerServer(t, func(w http.ResponseWriter, r *http.Request) {
		gotMethod, gotPath = r.Method, r.URL.Path
		w.Header().Set("Content-Length", strconv.Itoa(len(want)))
		_, _ = w.Write(want)
	})
	inst := testInstaller(srv)
	dl, err := (Downloader{Client: srv.Client(), MaxBytes: 1 << 20}).Open(context.Background(), inst)
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	defer func() { _ = dl.Close() }()
	if dl.Version != inst.Version || dl.Name != inst.Name || dl.Size != int64(len(want)) {
		t.Fatalf("Download = %+v size %d, want %+v size %d", dl.Installer, dl.Size, inst, len(want))
	}
	got, err := io.ReadAll(dl.Body)
	if err != nil {
		t.Fatalf("read body: %v", err)
	}
	if !bytes.Equal(got, want) {
		t.Fatalf("body = %d bytes, want the exact %d installer bytes", len(got), len(want))
	}
	if gotMethod != http.MethodGet || gotPath != "/"+testInstallerName {
		t.Fatalf("upstream request = %s %s", gotMethod, gotPath)
	}
}

func TestDownloaderFollowsHTTPSRedirect(t *testing.T) {
	want := []byte("redirected installer bytes")
	asset := newInstallerServer(t, func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write(want)
	})
	release := newInstallerServer(t, func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, asset.URL+"/"+testInstallerName, http.StatusFound)
	})
	dl, err := (Downloader{Client: release.Client(), MaxBytes: 1 << 20}).Open(context.Background(), testInstaller(release))
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	defer func() { _ = dl.Close() }()
	got, err := io.ReadAll(dl.Body)
	if err != nil {
		t.Fatalf("read body: %v", err)
	}
	if !bytes.Equal(got, want) {
		t.Fatalf("body = %q, want %q", got, want)
	}
}

func TestDownloaderRejectsUpstream(t *testing.T) {
	plain := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write([]byte("plain installer"))
	}))
	t.Cleanup(plain.Close)
	asset := newInstallerServer(t, func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write([]byte("asset installer"))
	})

	t.Run("upstream 500", func(t *testing.T) {
		srv := newInstallerServer(t, func(w http.ResponseWriter, _ *http.Request) {
			w.WriteHeader(http.StatusInternalServerError)
		})
		_, err := (Downloader{Client: srv.Client()}).Open(context.Background(), testInstaller(srv))
		if !errors.Is(err, ErrInstallerUpstream) {
			t.Fatalf("Open error = %v, want ErrInstallerUpstream", err)
		}
	})
	t.Run("initial url is not https", func(t *testing.T) {
		inst := Installer{Version: "1.2.4", Name: testInstallerName, URL: plain.URL + "/" + testInstallerName}
		_, err := (Downloader{Client: plain.Client()}).Open(context.Background(), inst)
		if !errors.Is(err, ErrInstallerUpstream) {
			t.Fatalf("Open error = %v, want ErrInstallerUpstream", err)
		}
	})
	t.Run("redirect to http", func(t *testing.T) {
		srv := newInstallerServer(t, func(w http.ResponseWriter, r *http.Request) {
			http.Redirect(w, r, plain.URL+"/"+testInstallerName, http.StatusFound)
		})
		_, err := (Downloader{Client: srv.Client()}).Open(context.Background(), testInstaller(srv))
		if !errors.Is(err, ErrInstallerUpstream) || !errors.Is(err, errRedirectScheme) {
			t.Fatalf("Open error = %v, want a non-https redirect rejection", err)
		}
	})
	t.Run("redirect to foreign host", func(t *testing.T) {
		// localhost serves the same asset, so only the host policy can reject it.
		target := strings.Replace(asset.URL, "127.0.0.1", "localhost", 1) + "/" + testInstallerName
		srv := newInstallerServer(t, func(w http.ResponseWriter, r *http.Request) {
			http.Redirect(w, r, target, http.StatusFound)
		})
		_, err := (Downloader{Client: srv.Client()}).Open(context.Background(), testInstaller(srv))
		if !errors.Is(err, ErrInstallerUpstream) || !errors.Is(err, errRedirectHost) {
			t.Fatalf("Open error = %v, want a foreign-host redirect rejection", err)
		}
	})
	t.Run("declared body too large", func(t *testing.T) {
		srv := newInstallerServer(t, func(w http.ResponseWriter, _ *http.Request) {
			w.Header().Set("Content-Length", "1048577")
		})
		_, err := (Downloader{Client: srv.Client(), MaxBytes: 1 << 20}).Open(context.Background(), testInstaller(srv))
		if !errors.Is(err, ErrInstallerTooLarge) {
			t.Fatalf("Open error = %v, want ErrInstallerTooLarge", err)
		}
	})
	t.Run("timeout before headers", func(t *testing.T) {
		srv := newInstallerServer(t, func(_ http.ResponseWriter, r *http.Request) {
			<-r.Context().Done()
		})
		_, err := (Downloader{Client: srv.Client(), Timeout: 50 * time.Millisecond}).Open(context.Background(), testInstaller(srv))
		if !errors.Is(err, ErrInstallerUpstream) || !errors.Is(err, context.DeadlineExceeded) {
			t.Fatalf("Open error = %v, want an upstream deadline", err)
		}
	})
}

func TestDownloaderStopsAtSizeCap(t *testing.T) {
	const max = 8
	srv := newInstallerServer(t, func(w http.ResponseWriter, _ *http.Request) {
		flusher := w.(http.Flusher)
		for i := 0; i < 32; i++ {
			_, _ = w.Write([]byte{byte(i)})
			flusher.Flush()
		}
	})
	dl, err := (Downloader{Client: srv.Client(), MaxBytes: max}).Open(context.Background(), testInstaller(srv))
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	defer func() { _ = dl.Close() }()
	n, err := io.Copy(io.Discard, dl.Body)
	if !errors.Is(err, ErrInstallerTooLarge) {
		t.Fatalf("read error = %v, want ErrInstallerTooLarge", err)
	}
	if n != max {
		t.Fatalf("read %d bytes, want exactly the %d byte cap", n, max)
	}
}

func TestDownloaderCancellationStopsUpstream(t *testing.T) {
	upstreamDone := make(chan struct{})
	srv := newInstallerServer(t, func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte("partial installer"))
		w.(http.Flusher).Flush()
		<-r.Context().Done()
		close(upstreamDone)
	})
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	dl, err := (Downloader{Client: srv.Client(), MaxBytes: 1 << 20}).Open(ctx, testInstaller(srv))
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	if _, err := io.ReadFull(dl.Body, make([]byte, 4)); err != nil {
		t.Fatalf("read prefix: %v", err)
	}
	cancel()
	_ = dl.Close()
	select {
	case <-upstreamDone:
	case <-time.After(5 * time.Second):
		t.Fatal("upstream request was not canceled")
	}
}
