package factory

import "strings"

// This file renders the per-instance service installers and uninstallers of the
// agent bundle. Every name derives from ServiceSuffix(instanceID), so several
// instances (HOST\INST1, HOST\INST2, ...) can live on one host: installing or
// removing one never touches the service or directory of another.

// instanceNames are the per-instance service, unit and directory names.
type instanceNames struct {
	id, suffix                           string
	winService, winDirRel                string
	unitName, unixDir                    string
	legacyWinService, legacyWinDirInProg string
	legacyUnitName, legacyUnixDir        string
}

func namesFor(instanceID, suffix string) instanceNames {
	return instanceNames{
		id: instanceID, suffix: suffix,
		winService: windowsServicePrefix + suffix, winDirRel: windowsInstallRoot + `\` + suffix,
		unitName: linuxServicePrefix + suffix, unixDir: linuxInstallRoot + "/" + suffix,
		legacyWinService: legacyWindowsServiceName, legacyWinDirInProg: legacyWindowsInstallDir,
		legacyUnitName: legacyLinuxServiceName, legacyUnixDir: legacyLinuxInstallDir,
	}
}

func (n instanceNames) replacer(binaryName string) *strings.Replacer {
	return strings.NewReplacer(
		"@ID@", n.id,
		"@WIN_SERVICE@", n.winService,
		"@WIN_DIR@", n.winDirRel,
		"@LEGACY_WIN_SERVICE@", n.legacyWinService,
		"@LEGACY_WIN_DIR@", n.legacyWinDirInProg,
		"@UNIT@", n.unitName,
		"@UNIX_DIR@", n.unixDir,
		"@LEGACY_UNIT@", n.legacyUnitName,
		"@LEGACY_UNIX_DIR@", n.legacyUnixDir,
		"@BIN@", binaryName,
		"@BIN_SH@", posixQuote(binaryName),
		"@CONF@", confName,
	)
}

// exitCheck returns a PowerShell line failing the installer when the previous
// native command exited non-zero ($ErrorActionPreference does not cover them).
func exitCheck(what string) string {
	return "if ($LASTEXITCODE -ne 0) { throw \"" + what + " failed with exit code $LASTEXITCODE\" }\n"
}

func systemdInstallScript(cfg agentConfig, n instanceNames) string {
	return n.replacer(cfg.binaryName).Replace(systemdInstallTemplate)
}

func windowsInstallScript(cfg agentConfig, n instanceNames) string {
	return n.replacer(cfg.binaryName).Replace(windowsInstallTemplate)
}

func systemdUninstallScript(n instanceNames) string {
	return n.replacer("").Replace(systemdUninstallTemplate)
}

func windowsUninstallScript(n instanceNames) string {
	return n.replacer("").Replace(windowsUninstallTemplate)
}
