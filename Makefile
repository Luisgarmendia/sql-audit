.PHONY: build lint fmt test web-install web-build desktop-build desktop-run

web-install:
	cd web && npm install

web-build:
	cd web && npm run build

desktop-build:
	cd desktop && cargo build

desktop-run:
	cd desktop && cargo run

build: web-build
	cd control-plane && go build ./...
	cd agent && cargo build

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
