---
title: controld on Linux
owner: TBD
sources:
  - control-plane/internal/svc/linux_plan.go
  - control-plane/internal/svc/platform_unix.go
  - control-plane/internal/svc/selfsigned.go
  - control-plane/internal/api/static/index.html
  - control-plane/internal/update/apply.go
verified: db5df24
status: current
---

# controld on Linux

`controld install-service` installs the control plane as a hardened systemd service that runs as a dedicated, unprivileged account.

## Install

```sh
sudo ./controld install-service [--data-dir DIR] [--http-addr ...] [--grpc-addr ...] [--agent-binary-dir DIR] \
  [--http-tls-cert FILE --http-tls-key FILE | --http-tls-self-signed] [--http-hosts NAMES]
```

The web console is embedded in the `controld` binary (`internal/api/static`), so the single binary serves it at `/` on the HTTP address; nothing else has to be copied to the server.

It needs root and does the following, in order:

1. Creates the system group and user `sqlaudit` when missing (`groupadd --system sqlaudit`, then `useradd --system --no-create-home --shell /usr/sbin/nologin --gid sqlaudit sqlaudit`). Existing accounts are reused unchanged. It then checks that any `--http-tls-cert/--http-tls-key` files exist and are readable by `sqlaudit`; on failure it stops here with the existing service still running.
2. Stops and disables an existing `sql-audit-platform.service` that it owns.
3. Copies the binary to `/opt/sql-audit-platform/platform/controld` (owned by root, 0755).
4. Creates the data directory `/var/lib/sql-audit-platform/platform` (0700) and the agent binary directory, and makes `sqlaudit` their owner.
5. Writes `/etc/systemd/system/sql-audit-platform.service`, then runs `daemon-reload`, `enable` and `restart`.

Running it again is safe: accounts are not recreated, ownership is re-applied and the unit is rewritten.

## HTTPS for the web console and API

The default `--http-addr` is `127.0.0.1:8080` (plain HTTP, loopback only). To reach the console from other machines, bind a non-loopback address **and** give it TLS. `install-service` refuses a non-loopback `--http-addr` without TLS (`refusing to serve the admin API in plaintext on a non-loopback address`), and the same check runs when `controld service` starts. Both flags go into the unit's `ExecStart`.

### Your own certificate

```sh
sudo ./controld install-service --http-addr 0.0.0.0:8443 \
  --http-tls-cert /etc/ssl/sql-audit/console.crt --http-tls-key /etc/ssl/sql-audit/console.key \
  --http-hosts audit.example.com
```

Both files must exist and be readable by `sqlaudit` (standard Unix rules: if `sqlaudit` owns the file the owner read bit decides, else if the file's group is `sqlaudit` the group read bit decides, else the world read bit decides). The installer creates the `sqlaudit` account first (idempotent) and checks this before it stops the running service or touches the unit, so a failed check leaves an existing install running unchanged; fix the permissions and re-run. A key owned by root with mode 0600 is not readable by the service, so run:

```sh
sudo chgrp sqlaudit /etc/ssl/sql-audit/console.key && sudo chmod 0640 /etc/ssl/sql-audit/console.key
```

The parent directories must be traversable by `sqlaudit` (not under `/home`, which `ProtectHome=yes` hides). `--http-hosts` lists the extra host names or IPs clients use in the URL (the API rejects unknown `Host` headers). Renewed certificates are read at startup: replace the files and run `sudo systemctl restart sql-audit-platform`.

### Self-signed certificate (testing and internal use only)

```sh
sudo ./controld install-service --http-addr 0.0.0.0:8443 --http-tls-self-signed \
  --http-hosts audit.example.com,10.0.0.5
```

This generates an ECDSA P-256 certificate valid for one year in the data dir (`http-tls.crt` 0644 and `http-tls.key` 0600, both owned by `sqlaudit`) with the subject names: the machine host name, `localhost`, `127.0.0.1`, `::1`, the specific `--http-addr` host (none for `0.0.0.0`) and every `--http-hosts` entry. An existing pair is kept on re-runs; delete both files and re-run `install-service` to regenerate (for example to add a name). Browsers and API clients show a trust warning until the certificate is imported. It cannot be combined with `--http-tls-cert/--http-tls-key`. Use a certificate from your CA, or a reverse proxy, for production.

### Firewall

Open only what you use: the console/API port (for example 8443) and the agent gRPC port (default 9443, mTLS).

```sh
# ufw (Ubuntu/Debian)
sudo ufw allow 9443/tcp
sudo ufw allow from 10.0.0.0/24 to any port 8443 proto tcp   # restrict the console to your admin network

# firewalld (RHEL/Fedora/SUSE)
sudo firewall-cmd --permanent --add-port=9443/tcp
sudo firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address=10.0.0.0/24 port port=8443 protocol=tcp accept'
sudo firewall-cmd --reload
```

### Reverse proxy (nginx)

Alternative: keep controld on loopback HTTP and let nginx terminate TLS. The API validates the `Host` header, so pass it through and list the public name in `--http-hosts`.

```sh
sudo ./controld install-service --http-addr 127.0.0.1:8080 --http-hosts audit.example.com
```

```nginx
server {
    listen 443 ssl;
    server_name audit.example.com;
    ssl_certificate     /etc/ssl/sql-audit/fullchain.pem;
    ssl_certificate_key /etc/ssl/sql-audit/privkey.pem;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-Proto $scheme;
    }
}
```

Agents do not go through the proxy: they connect straight to the gRPC port (9443) with mTLS, which must not be terminated by a proxy.

## Unit hardening

```ini
User=sqlaudit
Group=sqlaudit
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
ReadWritePaths=<data dir> [<agent binary dir, only when outside the data dir>]
AmbientCapabilities=CAP_NET_BIND_SERVICE   # only when --http-addr or --grpc-addr uses a port below 1024
```

`ProtectSystem=strict` makes the whole file system read-only except `ReadWritePaths`. Everything controld writes lives under the data dir: the database, CA, keys, `admin.token`, backups (staged in the data dir), the archive key, the archive consult directory (`archive-consult`), update staging, and the default `agent-bin`. Logs go to the journal (`journalctl -u sql-audit-platform`). Paths with spaces are escaped as `\x20` in the unit.

The agent unit generated by the factory (`install-systemd.sh`) uses the same account and the same options (`true` and `yes` are equivalent in systemd).

## Files outside the data dir

- **TLS certificate and key** (`--http-tls-cert`, `--http-tls-key`): see [HTTPS](#https-for-the-web-console-and-api); the `sqlaudit` user must be able to read them. `ProtectHome=yes` hides files under `/home`.
- **Archive destination outside the data dir** (set in the console under Storage): the service cannot write there until you allow it with a drop-in:

  ```sh
  sudo systemctl edit sql-audit-platform.service
  ```

  ```ini
  [Service]
  ReadWritePaths=/mnt/audit-archive
  ```

  Then make the directory writable by `sqlaudit` (`chown sqlaudit:sqlaudit /mnt/audit-archive`) and run `sudo systemctl restart sql-audit-platform`. The drop-in survives `install-service` re-runs because the main unit is not edited. Network mounts must be mounted before the service starts.
- **`controld restore` / `verify-archive`** run as the invoking user, not under the unit; run them with `sudo -u sqlaudit` so the files stay owned by `sqlaudit`.

## Upgrade from a root-run install

Earlier versions ran the unit as root. Run the new binary's `install-service` with the same flags:

1. The old unit is stopped.
2. `sqlaudit` is created if needed.
3. The data dir (and agent binary dir) is recursively handed to `sqlaudit`; no file is moved, deleted or rewritten, so the database, CA, master key and `admin.token` are kept.
4. The hardened unit is written and the service restarts.

If the data dir is not the default one, pass the same `--data-dir` as before. Do not run `uninstall-service` first: it removes the data dir unless `--keep-data` is given.

## Upgrade

To move to a new version, run the new binary's `install-service` with the same flags you installed with (including `--data-dir`, `--http-addr`, `--http-tls-*` or `--http-tls-self-signed`, `--http-hosts`). It replaces `/opt/sql-audit-platform/platform/controld`, rewrites the unit and restarts the service; data, the CA, keys and an existing self-signed pair are kept. Flags you omit fall back to defaults, so a forgotten `--http-tls-*` on a non-loopback address makes the command fail rather than expose plain HTTP. Take a backup first if you rely on it, and check `sudo controld status` afterwards. Edits made directly to the main unit file are overwritten; use a drop-in (`systemctl edit`) for extras.

## Upgrade with the release tarball

Every release publishes `sqlaudit-controld-X.Y.Z-linux-amd64.tar.gz` (static `controld`, `LICENSE`, this guide as `README.md`) and its `.sha256` next to a signed `latest.json` (see [release](release.md)).

When the web console or `GET /api/update` reports an update, `POST /api/update/apply` (admin) downloads the host's tarball into `update-staging-*` under the data directory, verifies its sha256 against the signed `latest.json` and answers with `staged_path`. controld never replaces its own binary on Linux: apply the staged file yourself.

```sh
TAR=/var/lib/sql-audit-platform/platform/update-staging-NNN/sqlaudit-controld-X.Y.Z-linux-amd64.tar.gz   # staged_path, or download it from the release page
sha256sum -c sqlaudit-controld-X.Y.Z-linux-amd64.tar.gz.sha256   # only when you downloaded it yourself
sudo tar -xzf "$TAR" -C /tmp
sudo /tmp/sqlaudit-controld-X.Y.Z-linux-amd64/controld install-service <the same flags as the original install>
```

`install-service` replaces the binary, rewrites the unit and restarts the service, exactly as in [Upgrade](#upgrade). Check `sudo controld status` and `GET /api/update` (`current_version`) afterwards, and remove the staging directory when done. Rollback is the same procedure with the previous release's tarball.

## Serving agent updates from this host

Controld serves the agent binary of each platform from `--agent-binary-dir` (default `<data-dir>/agent-bin`): put `linux-amd64/agent-bin` and, for Windows agents, `windows-amd64/agent-bin.exe` there; a flat `agent-bin` still works for this host's own architecture. See [agent self-update](agent-update.md#which-binary-the-agent-gets-per-os-and-architecture).

## Uninstall

```sh
sudo controld uninstall-service --keep-data   # keep database, CA and keys
sudo controld uninstall-service               # also removes the data dir
```

The `sqlaudit` user and group are never removed (they may own kept data); remove them with `userdel sqlaudit` once the data dir is gone.
