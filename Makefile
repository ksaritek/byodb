.PHONY: all build check test clippy fmt clean doc watch

all: fmt clippy test

build:
	cargo build

release:
	cargo build --release

check:
	cargo check

test:
	cargo test

test-verbose:
	cargo test -- --nocapture

clippy:
	cargo clippy --all-targets --all-features -- -D warnings

fmt:
	cargo fmt

fmt-check:
	cargo fmt -- --check

doc:
	cargo doc --no-deps --open

clean:
	cargo clean

watch:
	cargo watch -x test

ci: fmt-check clippy test
	@echo "All CI checks passed!"

fix:
	cargo clippy --fix --allow-dirty --allow-staged

update:
	cargo update

audit:
	cargo audit
