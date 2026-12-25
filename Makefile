.DEFAULT_GOAL := help
.PHONY: help setup hooks tools dev fmt fmt-check check lint test build verify audit security doc-backend test-gnome-isolated test-install-gnome update-local clean

help: ## Show available commands
	@grep -E '^[a-zA-Z_-]+:.*?## ' $(MAKEFILE_LIST) | sort | awk 'BEGIN {FS = ":.*?## "}; {printf "%-16s %s\n", $$1, $$2}'

doc-backend: ## Print the spec document backend
	@echo local

setup: ## Install components and fetch locked dependencies
	rustup component add rustfmt clippy
	cargo fetch --locked
	$(MAKE) --no-print-directory hooks

hooks: ## Install commit, message and push hooks
	uvx pre-commit install --hook-type pre-commit --hook-type commit-msg --hook-type pre-push

tools: ## Install optional audit tools (cargo-audit, cargo-deny)
	cargo install cargo-audit --locked
	cargo install cargo-deny --locked

dev: ## Run the application
	cargo run --locked

fmt: ## Format Rust source
	cargo fmt --all

fmt-check: ## Check Rust formatting
	cargo fmt --all -- --check

check: ## Check all targets and features
	cargo check --locked --all-targets --all-features

lint: ## Run Clippy with warnings denied
	cargo clippy --locked --all-targets --all-features -- -D warnings

test: ## Run all tests
	cargo test --locked --all-targets

build: ## Build the optimized release binary
	cargo build --release --locked

verify: check fmt-check lint test build ## Run all local required checks

audit: ## Audit dependencies and licenses (requires cargo-audit and cargo-deny)
	@command -v cargo-audit >/dev/null 2>&1 || { echo "cargo-audit not found; run 'make tools'"; exit 1; }
	@command -v cargo-deny >/dev/null 2>&1 || { echo "cargo-deny not found; run 'make tools'"; exit 1; }
	cargo audit
	cargo deny check

security: audit ## Audit the dependency graph and licenses

test-gnome-isolated: ## Run isolated headless GNOME Shell bridge tests (host tooling required)
	bash scripts/test-gnome-isolated.sh

test-install-gnome: ## Run isolated install script checks (host tooling required)
	bash scripts/test-install-gnome.sh

update-local: ## Build, reinstall and restart the local clip-kit install
	bash scripts/update-local.sh

clean: ## Remove Cargo build output
	cargo clean
