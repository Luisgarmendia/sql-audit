VERSION ?= 0.1.18
GO_VERSION_LDFLAGS := -X github.com/sqlaudit/control-plane/internal/version.Version=$(VERSION)

.PHONY: build lint fmt test web-install web-build desktop-build desktop-run host-installer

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
	cd desktop && cargo build --release --bin sql-audit-desktop --bin sqlaudit-platform-setup --bin sqlaudit-agent-setup
	cd agent && SQLAUDIT_VERSION=$(VERSION) cargo build --release --package agent-bin
	mkdir -p dist
	cd control-plane && go run ./cmd/packhost \
		-setup ../desktop/target/release/sqlaudit-platform-setup.exe \
		-out ../dist/sqlaudit-platform-setup-$(VERSION).exe \
		-version "$(VERSION)" \
		-controld dist/controld.exe \
		-desktop ../desktop/target/release/sql-audit-desktop.exe \
		-agent ../agent/target/release/agent-bin.exe \
		-agent-setup ../desktop/target/release/sqlaudit-agent-setup.exe
