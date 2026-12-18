# Ghost's entry points. `make` alone lists them, grouped by what you are doing.
#
# Working on Ghost (local dictation companion for Linux):
#   make prereqs   what this machine is missing to build Ghost
#   make setup     once per machine: the build, Silero + Parakeet, Ghost's folder
#   make dev       the daemon and the desktop app from this checkout; Ctrl+C stops both
#   make reload    rebuild and restart the daemon after a Rust change
#   make dictate   toggle dictation on the running daemon

SHELL := /bin/bash
.DEFAULT_GOAL := help

ENV_FILE ?= $(if $(wildcard .env),.env,$(HOME)/.config/ghost/settings.env)
SETTINGS := $(HOME)/.config/ghost/settings.env
UV ?= uv
export ENV_FILE UV

GHOSTD := target/debug/ghostd
DEV_GHOSTD := $(CURDIR)/target/debug/ghostd run$$

define load_env
set -a; [[ -r "$(ENV_FILE)" ]] && . "$(ENV_FILE)"; set +a; export GHOST_SETTINGS_LOADED=1;
endef

define no_dev_daemon
if pgrep -f '$(DEV_GHOSTD)' >/dev/null; then \
  echo "This checkout's ghostd is running; stop it first (Ctrl+C in make dev, or make stop)."; exit 1; fi;
endef

define ghostd
cargo build -q -p ghostd || exit 1; $(load_env) $(GHOSTD)
endef

.PHONY: help licences prereqs setup sync env passwords \
        dev daemon desktop desktop-web reload start stop restart \
        dictate status check restore-volumes \
        lint fmt test deny typecheck contract web ci api-schema version release screenshots marks \
        nightly-install nightly-remove nightly-status \
        deploy deploy-rollback deploy-status trial-ghostd trial-ghostd-rollback service-on service-off service-logs service-install \
        bundle sidecars onnxruntime models

help: ## list the targets
	@awk 'BEGIN {FS = ":.*## "} /^##@ / {printf "\n%s\n", substr($$0, 5)} /^[a-z][a-z-]*:.*## / {printf "  %-16s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

##@ Set up, once per machine (safe to repeat)

prereqs: ## check the system packages, Rust, Node, pnpm and uv (never runs sudo)
	@scripts/prereqs.sh

setup: ## prereqs, build ghostd, sync Python tools, fetch ONNX Runtime + Silero + Parakeet, pnpm install, seed settings.env
	@scripts/prereqs.sh
	cargo build -p ghostd --bin ghostd
	$(UV) sync
	@$(MAKE) --no-print-directory onnxruntime
	@$(MAKE) --no-print-directory models
	pnpm install
	@$(MAKE) --no-print-directory env
	@$(ghostd) check || true
	@echo; echo "Ready: make dev starts the daemon and the desktop app from this checkout."

sync: ## install or refresh the Python repository tools
	$(UV) sync

onnxruntime: ## fetch ONNX Runtime 1.24.4 into ~/.cache/ghost/onnxruntime/
	@scripts/onnxruntime.sh >/dev/null

models: ## fetch Silero VAD and Parakeet TDT 0.6B v3 (2.5 GB) into ~/.cache/ghost/models/
	@scripts/models.sh >/dev/null
	@scripts/models.sh parakeet >/dev/null

env: ## seed ~/.config/ghost/settings.env on first run (passwords live in Ghost's vault: make passwords)
	@if [[ ! -e "$(SETTINGS)" ]]; then \
	  mkdir -p "$(dir $(SETTINGS))"; cp infra/example/settings.env "$(SETTINGS)"; \
	  echo "seeded $(SETTINGS); non-secret settings only (passwords: make passwords)"; \
	fi

passwords: ## list secret names in Ghost's vault
	@$(ghostd) passwords list

##@ Develop: Ghost from this checkout

dev: ## run ghostd and the desktop app from this checkout; Ctrl+C stops both
	@scripts/dev.sh

daemon: ## run ghostd only (GHOST_DEBUG_AUDIO=1 make daemon to inspect capture)
	@scripts/dev.sh daemon

desktop: ## run the desktop app only (Tauri window, hot reload) against the active daemon
	@scripts/dev.sh desktop

desktop-web: ## run the UI in a browser at http://localhost:1420
	@pnpm dev:desktop

screenshots: ## capture UI screenshots from the mock UI
	@scripts/screenshots.sh $(SHOTS)

marks: ## regenerate desktop icons, tray icons, favicons and site marks from packages/ui/src/mark.ts
	@node packages/ui/scripts/marks.mjs desktop
	@node packages/ui/scripts/marks.mjs site

reload: ## rebuild and restart the daemon started by make dev or make daemon
	@scripts/dev.sh reload

start: ## start ghostd in the background, logging to /tmp/ghostd.log
	@scripts/dev.sh preflight
	@cargo build -q -p ghostd
	@$(load_env) GHOST_LAUNCHER=make-start nohup $(CURDIR)/$(GHOSTD) run > /tmp/ghostd.log 2>&1 & echo "ghostd started, log: /tmp/ghostd.log"

stop: ## stop this checkout's daemon and wait for it to exit
	@if ! pkill -INT -f '$(DEV_GHOSTD)'; then echo "ghostd not running"; exit 0; fi; \
	echo "ghostd stopping"; \
	for i in $$(seq 1 30); do pgrep -f '$(DEV_GHOSTD)' >/dev/null || { echo "ghostd stopped"; exit 0; }; sleep 0.5; done; \
	echo "ghostd still running after 15 s; sending TERM"; pkill -TERM -f '$(DEV_GHOSTD)'; \
	for i in $$(seq 1 10); do pgrep -f '$(DEV_GHOSTD)' >/dev/null || { echo "ghostd stopped"; exit 0; }; sleep 0.5; done; \
	echo "ghostd did not stop (pid $$(pgrep -f '$(DEV_GHOSTD)' | tr '\n' ' ')); check it before starting another"; exit 1

restart: stop start ## stop and restart the background daemon

##@ Talk to the running Ghost

dictate: ## toggle dictation on the running daemon (or ACTION=start|stop|cancel|status)
	@$(ghostd) dictate $(or $(ACTION),toggle)

status: ## print daemon status JSON
	@$(ghostd) status

check: ## verify ONNX Runtime, Silero, Parakeet, and system readiness
	@$(ghostd) check

restore-volumes: ## undo volume ducking if ghostd exited unexpectedly
	@$(ghostd) restore-volumes

##@ Before you push (CI runs these)

ci: lint test deny typecheck contract web ## run all local CI checks

lint: ## rustfmt, clippy, and ruff checks
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings
	$(UV) run ruff check .
	$(UV) run ruff format --check .

fmt: ## format Rust and Python files
	cargo fmt --all
	$(UV) run ruff format .

test: ## run Rust tests (cargo nextest) and Python tools tests (pytest)
	cargo nextest run --workspace
	$(UV) run --project tools pytest -q

deny: ## verify crate advisories and licences with cargo-deny
	cargo deny check

typecheck: ## typecheck TypeScript apps and packages
	pnpm typecheck

contract: ## verify openapi.json and generated TS client are current
	cargo run -q -p ghost-api --bin ghost-api-export --locked | diff -u packages/api/openapi.json -
	pnpm gen:check

web: ## run Vitest and build the desktop frontend
	pnpm test
	pnpm build

licences: ## regenerate apps/desktop/public/licences.json from Cargo.lock and pnpm-lock.yaml
	$(UV) run --project tools python tools/licences.py

api-schema: ## regenerate packages/api/openapi.json and the generated TS client
	@set -e; out=packages/api/openapi.json; \
	tmp=$$(mktemp "$$out.XXXXXX"); trap 'rm -f "$$tmp"' EXIT; \
	cargo run -q -p ghost-api --bin ghost-api-export > "$$tmp"; \
	test -s "$$tmp"; chmod 644 "$$tmp"; mv -f "$$tmp" "$$out"
	pnpm gen

##@ Versions and releases

version: ## show version, or write it everywhere with V=YYYY.M.N or V=next
	@if [[ -z "$(V)" ]]; then python3 tools/version.py; exit; fi; \
	if [[ "$(V)" == next ]]; then git fetch --quiet --tags origin || echo "couldn't fetch tags; counting the local ones"; fi; \
	python3 tools/version.py set "$(V)"

release: ## on main once the version PR merged: tag HEAD vYYYY.M.N (never pushes)
	@python3 tools/version.py release

NIGHTLY := $(HOME)/.local/share/ghost-nightly
nightly-install: ## install the nightly release timer
	install -D -m 755 scripts/nightly-release.sh $(NIGHTLY)/nightly-release.sh
	mkdir -p $(HOME)/.config/systemd/user
	install -m 644 infra/systemd/ghost-nightly-release.service infra/systemd/ghost-nightly-release.timer $(HOME)/.config/systemd/user/
	systemctl --user daemon-reload
	systemctl --user enable --now ghost-nightly-release.timer
	@systemctl --user list-timers ghost-nightly-release.timer --no-pager

nightly-remove: ## remove the nightly release timer
	-systemctl --user disable --now ghost-nightly-release.timer
	rm -f $(HOME)/.config/systemd/user/ghost-nightly-release.service $(HOME)/.config/systemd/user/ghost-nightly-release.timer
	rm -rf $(NIGHTLY)
	systemctl --user daemon-reload

nightly-status: ## inspect nightly release timer status
	@systemctl --user list-timers ghost-nightly-release.timer --no-pager
	@journalctl --user -u ghost-nightly-release.service -n 20 --no-pager

##@ Headless user service (systemd --user)

deploy: ## build HEAD, check it, switch the service to it and restart
	@$(no_dev_daemon) scripts/deploy.sh deploy

deploy-rollback: ## switch the service back to the previous build
	@$(no_dev_daemon) scripts/deploy.sh rollback

deploy-status: ## show which build the service runs
	@scripts/deploy.sh status

TRIAL_GHOSTD ?= $(HOME)/.local/bin/ghostd-trial
trial-ghostd: ## fast non-LTO dev-opt build of ghostd installed to ~/.local/bin/ghostd-trial
	@set -euo pipefail; \
	wrapper="$${RUSTC_WRAPPER:-}"; \
	if [[ -z "$$wrapper" ]] && command -v sccache >/dev/null 2>&1; then wrapper=sccache; fi; \
	echo "trial-ghostd: building ghostd (--profile dev-opt$${wrapper:+, RUSTC_WRAPPER=$$wrapper})"; \
	RUSTC_WRAPPER="$$wrapper" cargo build --profile dev-opt -p ghostd --bin ghostd; \
	bin="$${CARGO_TARGET_DIR:-target}/dev-opt/ghostd"; \
	install -D -m 755 "$$bin" "$(TRIAL_GHOSTD)"; \
	sha=$$(git rev-parse --short HEAD 2>/dev/null || echo unknown); \
	echo "trial-ghostd: installed $(TRIAL_GHOSTD) ($$sha, $$(du -h "$(TRIAL_GHOSTD)" | cut -f1))"; \
	if [[ "$${SWAP:-0}" == "1" ]]; then \
	  if systemctl --user is-active --quiet ghostd 2>/dev/null; then \
	    mkdir -p "$(HOME)/.config/systemd/user/ghostd.service.d"; \
	    printf '# Written by make trial-ghostd SWAP=1\n[Service]\nExecStart=\nExecStart=%s run\nExecStopPost=\nExecStopPost=%s restore-volumes\n' \
	      "$(TRIAL_GHOSTD)" "$(TRIAL_GHOSTD)" > "$(HOME)/.config/systemd/user/ghostd.service.d/90-trial.conf.tmp"; \
	    mv -f "$(HOME)/.config/systemd/user/ghostd.service.d/90-trial.conf.tmp" "$(HOME)/.config/systemd/user/ghostd.service.d/90-trial.conf"; \
	    systemctl --user daemon-reload && systemctl --user restart ghostd; \
	    echo "trial-ghostd: active via systemd drop-in 90-trial.conf (rollback: make trial-ghostd-rollback)"; \
	  else \
	    echo "trial-ghostd: ghostd user service is not active; stop any running ghostd and run: $(TRIAL_GHOSTD) run"; \
	  fi; \
	fi

trial-ghostd-rollback: ## remove the trial ghostd drop-in and binary
	@set -euo pipefail; \
	dropin="$(HOME)/.config/systemd/user/ghostd.service.d/90-trial.conf"; \
	if [[ -e "$$dropin" ]]; then \
	  rm -f "$$dropin"; \
	  systemctl --user daemon-reload; \
	  if systemctl --user is-enabled --quiet ghostd 2>/dev/null || systemctl --user is-active --quiet ghostd 2>/dev/null; then \
	    systemctl --user restart ghostd; \
	  fi; \
	fi; \
	rm -f "$(TRIAL_GHOSTD)"

service-on: ## start the user service now and at login
	@$(no_dev_daemon) systemctl --user enable --now ghostd && echo "ghostd service on"

service-off: ## stop and disable the user service
	@systemctl --user disable --now ghostd && echo "ghostd service off"

service-logs: ## follow the user service logs
	journalctl --user -u ghostd -f

service-install: ## install the ghostd systemd user unit
	mkdir -p $(HOME)/.config/systemd/user
	install -m 644 infra/systemd/ghostd.service $(HOME)/.config/systemd/user/
	systemctl --user daemon-reload

##@ The bundle (.deb and AppImage)

bundle: ## build release ghostd + desktop app into target/release/bundle/
	@pnpm tauri build

sidecars: ## stage ghostd, ONNX Runtime, Silero VAD, and ghost-build.json for Tauri
	@scripts/sidecars.sh
