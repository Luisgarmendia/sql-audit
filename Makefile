VERSION ?= 0.1.49
GO_VERSION_LDFLAGS := -X github.com/sqlaudit/control-plane/internal/version.Version=$(VERSION)
PACKHOST_ARGS ?=

.PHONY: build lint fmt test web-install web-build desktop-build desktop-run host-installer release release-linux require-version

web-install:
	cd web && npm install

web-build:
	cd web && npm run build

desktop-build:
	cd desktop && cargo build

desktop-run:
	cd desktop && cargo run

build: web-build
	cd control-plane && go build -ldflags "$(GO_VERSION_LDFLAGS)" ./...
	cd agent && SQLAUDIT_VERSION=$(VERSION) cargo build

lint:
	cd proto && buf lint
	cd control-plane && go vet ./...
	cd agent && cargo clippy --workspace -- -D warnings

fmt:
	cd control-plane && gofmt -w .
	cd agent && cargo fmt
	cd proto && buf format -w

test:
	cd control-plane && go test ./...
	cd agent && cargo test --workspace

host-installer:
	cd control-plane && go build -ldflags "$(GO_VERSION_LDFLAGS)" -o dist/controld.exe ./cmd/controld
	cd desktop && cargo build --release --bin sql-audit-desktop --bin sqlaudit-tui --bin sqlaudit-platform-setup --bin sqlaudit-agent-setup
	cd agent && SQLAUDIT_VERSION=$(VERSION) cargo build --release --package agent-bin
	mkdir -p dist
	cd control-plane && go run ./cmd/packhost \
		-setup ../desktop/target/release/sqlaudit-platform-setup.exe \
		-out ../dist/sqlaudit-platform-setup-$(VERSION).exe \
		-version "$(VERSION)" \
		-controld dist/controld.exe \
		-desktop ../desktop/target/release/sql-audit-desktop.exe \
		-tui ../desktop/target/release/sqlaudit-tui.exe \
		-agent ../agent/target/release/agent-bin.exe \
		-agent-setup ../desktop/target/release/sqlaudit-agent-setup.exe $(PACKHOST_ARGS)

require-version:
	@if [ -z "$(VERSION)" ] || [ "$(origin VERSION)" != "command line" ]; then \
		echo "release: VERSION must be passed on the command line, e.g. make release VERSION=0.1.18" >&2; \
		exit 1; \
	fi

# Release builds also write the update descriptor next to the installer.
release: PACKHOST_ARGS := -latest ../dist/latest.json
release: require-version web-build host-installer

# Linux release tarballs (run on Linux; the release workflow's linux job does).
# controld is a static cgo-free build with the web console embedded, and the
# agent a static musl build. Each tarball holds the binary, LICENSE and the
# install/systemd notes as README.md, and gets a sha256sum-compatible file.
LINUX_STAGE := dist/linux-stage

release-linux: require-version web-build
	mkdir -p dist $(LINUX_STAGE)/sqlaudit-controld-$(VERSION)-linux-amd64 $(LINUX_STAGE)/sqlaudit-agent-$(VERSION)-linux-amd64
	cd control-plane && CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -ldflags "$(GO_VERSION_LDFLAGS)" \
		-o ../$(LINUX_STAGE)/sqlaudit-controld-$(VERSION)-linux-amd64/controld ./cmd/controld
	cd agent && SQLAUDIT_VERSION=$(VERSION) cargo build --release --package agent-bin --target x86_64-unknown-linux-musl
	cp agent/target/x86_64-unknown-linux-musl/release/agent-bin $(LINUX_STAGE)/sqlaudit-agent-$(VERSION)-linux-amd64/agent-bin
	cp LICENSE $(LINUX_STAGE)/sqlaudit-controld-$(VERSION)-linux-amd64/LICENSE
	cp LICENSE $(LINUX_STAGE)/sqlaudit-agent-$(VERSION)-linux-amd64/LICENSE
	cp docs/operations/controld-on-linux.md $(LINUX_STAGE)/sqlaudit-controld-$(VERSION)-linux-amd64/README.md
	cp docs/operations/agent-on-linux.md $(LINUX_STAGE)/sqlaudit-agent-$(VERSION)-linux-amd64/README.md
	for product in controld agent; do \
		name=sqlaudit-$$product-$(VERSION)-linux-amd64; \
		tar --sort=name --owner=0 --group=0 --numeric-owner --mtime='1980-01-01 00:00:00' \
			-C $(LINUX_STAGE) -czf dist/$$name.tar.gz $$name && \
		(cd dist && sha256sum $$name.tar.gz > $$name.tar.gz.sha256) || exit 1; \
	done
