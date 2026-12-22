package update

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"path"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/version"
)

const (
	// InstallerAssetPrefix and InstallerAssetSuffix identify the platform
	// installer among a release's assets.
	InstallerAssetPrefix = "sqlaudit-platform-setup-"
	InstallerAssetSuffix = ".exe"

	// DefaultInstallerTimeout bounds one installer download end to end.
	DefaultInstallerTimeout = 5 * time.Minute
	// DefaultInstallerMaxBytes caps one installer download (256 MiB).
	DefaultInstallerMaxBytes = 256 << 20
)

var (
	// ErrInstallerUpstream means the release host failed, timed out, or
	// redirected somewhere the downloader refuses to follow.
	ErrInstallerUpstream = errors.New("update installer upstream failed")
	// ErrInstallerTooLarge means the installer exceeded the size cap.
	ErrInstallerTooLarge = errors.New("update installer is too large")

	errRedirectScheme = errors.New("redirect to a non-https URL")
	errRedirectHost   = errors.New("redirect to a foreign host")
)

// Installer identifies one platform installer asset of a verified release.
type Installer struct {
	Version string
	Name    string
	URL     string
}

// InstallerAsset resolves the platform installer asset from st for current.
// It reports false when st carries a check error, is not strictly newer than
// current, or does not name a plain platform installer file with a URL.
func InstallerAsset(current string, st Status) (Installer, bool) {
	if st.Err != "" || !version.StrictlyNewer(st.LatestVersion, current) {
		return Installer{}, false
	}
	name := strings.TrimSpace(st.Installer)
	if !strings.HasPrefix(name, InstallerAssetPrefix) || !strings.HasSuffix(name, InstallerAssetSuffix) {
		return Installer{}, false
	}
	// The name ends up in a Content-Disposition header and must stay a plain
	// file name, so no separators, quotes or control characters.
	if name == "." || name == ".." || path.Base(name) != name ||
		strings.ContainsAny(name, "/\\\"\r\n") || strings.ContainsFunc(name, func(r rune) bool { return r < ' ' || r == 0x7f }) {
		return Installer{}, false
	}
	source := strings.TrimSpace(st.InstallerURL)
	if source == "" {
		return Installer{}, false
	}
	return Installer{Version: st.LatestVersion, Name: name, URL: source}, true
}

// Downloader streams a platform installer without writing it to disk. The
// zero value downloads from the release host with a 5 minute timeout and a
// 256 MiB cap.
type Downloader struct {
	Client   *http.Client
	Timeout  time.Duration
	MaxBytes int64
}

// Download is one open installer stream.
type Download struct {
	Installer
	// Size is the declared body length, or -1 when the host sends none.
	Size int64
	Body io.ReadCloser

	cancel context.CancelFunc
}

// Close releases the upstream connection and the download timeout.
func (d *Download) Close() error {
	err := d.Body.Close()
	d.cancel()
	return err
}

// Open starts the bounded download of inst. Failures are ErrInstallerUpstream
// or ErrInstallerTooLarge and happen before any body is returned when the
// host answers an error, redirects somewhere unsafe, times out, or declares a
// body over the cap.
func (d Downloader) Open(ctx context.Context, inst Installer) (*Download, error) {
	u, err := url.Parse(strings.TrimSpace(inst.URL))
	if err != nil || u.Scheme != "https" || u.Host == "" {
		return nil, fmt.Errorf("%w: installer URL must be https", ErrInstallerUpstream)
	}
	timeout := d.Timeout
	if timeout <= 0 {
		timeout = DefaultInstallerTimeout
	}
	ctx, cancel := context.WithTimeout(ctx, timeout)
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, u.String(), nil)
	if err != nil {
		cancel()
		return nil, fmt.Errorf("%w: invalid installer request", ErrInstallerUpstream)
	}
	resp, err := d.client().Do(req)
	if err != nil {
		cancel()
		return nil, upstreamError(err)
	}
	if resp.StatusCode != http.StatusOK {
		_ = resp.Body.Close()
		cancel()
		return nil, fmt.Errorf("%w: release host answered HTTP %d", ErrInstallerUpstream, resp.StatusCode)
	}
	maxBytes := d.MaxBytes
	if maxBytes <= 0 {
		maxBytes = DefaultInstallerMaxBytes
	}
	if resp.ContentLength > maxBytes {
		_ = resp.Body.Close()
		cancel()
		return nil, fmt.Errorf("%w: %d bytes declared, limit %d", ErrInstallerTooLarge, resp.ContentLength, maxBytes)
	}
	return &Download{
		Installer: inst,
		Size:      resp.ContentLength,
		Body:      &cappedReader{r: resp.Body, remaining: maxBytes},
		cancel:    cancel,
	}, nil
}

// client returns a copy of the configured client with the installer redirect
// policy, so the caller's client is never mutated.
func (d Downloader) client() *http.Client {
	base := d.Client
	if base == nil {
		base = &http.Client{}
	}
	client := *base
	client.CheckRedirect = checkInstallerRedirect
	return &client
}

// checkInstallerRedirect follows only https redirects to GitHub or back to the
// host the download started from.
func checkInstallerRedirect(req *http.Request, via []*http.Request) error {
	if len(via) >= 10 {
		return errors.New("stopped after 10 redirects")
	}
	if req.URL.Scheme != "https" {
		return errRedirectScheme
	}
	host := strings.ToLower(req.URL.Hostname())
	if host == "" {
		return errRedirectHost
	}
	if len(via) > 0 && strings.EqualFold(host, via[0].URL.Hostname()) {
		return nil
	}
	if host == "github.com" || strings.HasSuffix(host, ".github.com") || strings.HasSuffix(host, ".githubusercontent.com") {
		return nil
	}
	return errRedirectHost
}

// upstreamError keeps the cause chain (so errors.Is still sees cancellations)
// but drops the *url.Error wrapper, whose message carries the signed URL.
func upstreamError(err error) error {
	var uerr *url.Error
	if errors.As(err, &uerr) {
		err = uerr.Err
	}
	return fmt.Errorf("%w: %w", ErrInstallerUpstream, err)
}

// cappedReader fails with ErrInstallerTooLarge as soon as the body has more
// than remaining bytes, reading at most one byte past the cap to detect it.
type cappedReader struct {
	r         io.Reader
	remaining int64
}

func (c *cappedReader) Read(p []byte) (int, error) {
	if c.remaining < 0 {
		return 0, ErrInstallerTooLarge
	}
	if c.remaining == 0 {
		var probe [1]byte
		n, err := io.ReadFull(c.r, probe[:])
		if n > 0 {
			c.remaining = -1
			return 0, ErrInstallerTooLarge
		}
		if err == io.EOF || err == io.ErrUnexpectedEOF {
			return 0, io.EOF
		}
		return 0, err
	}
	if int64(len(p)) > c.remaining {
		p = p[:c.remaining]
	}
	n, err := c.r.Read(p)
	c.remaining -= int64(n)
	return n, err
}

func (c *cappedReader) Close() error {
	if rc, ok := c.r.(io.ReadCloser); ok {
		return rc.Close()
	}
	return nil
}
