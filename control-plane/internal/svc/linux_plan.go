package svc

import (
	"io/fs"
	"path"
	"path/filepath"
	"strconv"
	"strings"
)

const (
	// ServiceUser is the dedicated system account the Linux unit runs as.
	ServiceUser = "sqlaudit"
	// ServiceGroup is the primary group of ServiceUser.
	ServiceGroup = "sqlaudit"
	nologinShell = "/usr/sbin/nologin"
	// firstUnprivilegedPort is the lowest port a non-root process may bind
	// without CAP_NET_BIND_SERVICE.
	firstUnprivilegedPort = 1024
)

// AccountCommands lists the commands that create the service group and user
// that do not exist yet. Both existing yields no commands, so a re-run is a
// no-op.
func AccountCommands(userExists, groupExists bool) [][]string {
	var cmds [][]string
	if !groupExists {
		cmds = append(cmds, []string{"groupadd", "--system", ServiceGroup})
	}
	if !userExists {
		cmds = append(cmds, []string{
			"useradd", "--system", "--no-create-home", "--shell", nologinShell,
			"--gid", ServiceGroup, ServiceUser,
		})
	}
	return cmds
}

func isUnder(dir, parent string) bool {
	dir, parent = path.Clean(dir), path.Clean(parent)
	return dir == parent || strings.HasPrefix(dir, strings.TrimRight(parent, "/")+"/")
}

// OwnedDirs lists the directories the service account must own: the data
// directory (database, keys, backups, archive consult and update staging
// all live under it) and the agent binary directory when it is elsewhere.
func OwnedDirs(opts InstallOptions) []string {
	dirs := []string{path.Clean(opts.DataDir)}
	if !isUnder(opts.AgentBinaryDir, opts.DataDir) {
		dirs = append(dirs, path.Clean(opts.AgentBinaryDir))
	}
	return dirs
}

// UnitReadWritePaths are the ReadWritePaths= entries of the unit: exactly the
// directories controld writes at runtime. External archive destinations are
// not listed; they need a systemd drop-in (see docs/operations/controld-on-linux.md).
func UnitReadWritePaths(opts InstallOptions) []string {
	return OwnedDirs(opts)
}

// systemdPathArg escapes whitespace so a path stays one ReadWritePaths= entry.
func systemdPathArg(p string) string {
	return strings.NewReplacer(`\`, `\x5c`, " ", `\x20`, "\t", `\x09`).Replace(p)
}

func listensOnPrivilegedPort(addrs ...string) bool {
	for _, a := range addrs {
		port, err := ParseGRPCPort(a)
		if err != nil {
			continue
		}
		if p, err := strconv.Atoi(port); err == nil && p < firstUnprivilegedPort {
			return true
		}
	}
	return false
}

func systemdServiceSecurity(opts InstallOptions) string {
	rw := make([]string, 0, 2)
	for _, p := range UnitReadWritePaths(opts) {
		rw = append(rw, systemdPathArg(p))
	}
	s := "User=" + ServiceUser + "\n" +
		"Group=" + ServiceGroup + "\n" +
		"NoNewPrivileges=yes\n" +
		"ProtectSystem=strict\n" +
		"ProtectHome=yes\n" +
		"PrivateTmp=yes\n" +
		"ReadWritePaths=" + strings.Join(rw, " ") + "\n"
	if listensOnPrivilegedPort(opts.HTTPAddr, opts.GRPCAddr) {
		s += "AmbientCapabilities=CAP_NET_BIND_SERVICE\n"
	}
	return s
}

// chownTree changes the owner of root and everything below it (symlinks are
// not followed). It is idempotent and never modifies content.
func chownTree(root string, uid, gid int, lchown func(string, int, int) error) error {
	return filepath.WalkDir(root, func(p string, _ fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		return lchown(p, uid, gid)
	})
}
