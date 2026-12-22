# Rashy: one-word entry points. Everything stays inside this folder (.venv, app/build).
PY := .venv/bin/python
CLI := $(PY) -m rashy.cli

.PHONY: app app-debug app-stable app-adhoc forget-signing brain-only open brain doctor demo dmg dmg-check reinstall safechat verify-flow test test-python test-swift clean help

help:
	@echo "make app         Python brain + Rashy.app in one go (scripts/install.sh), signed with a"
	@echo "                 stable identity so rebuilds keep macOS permissions (the build says which)"
	@echo "make app-debug   same, with a faster debug build of the app"
	@echo "make app-adhoc   same as make app, ad-hoc signed (permissions drop on each rebuild)"
	@echo "make forget-signing  delete the local signing identity make app created (its own keychain)"
	@echo "make open        open app/build/Rashy.app"
	@echo "make doctor      check permissions, keys and models, with fixes in plain words"
	@echo "make demo        safe dry run in the terminal with the scripted demo model (no key)"
	@echo "make brain       run the brain on ws://127.0.0.1:8765 (the app starts one by itself)"
	@echo "make dmg         dist/Rashy.dmg with the brain inside (scripts/build_dmg.sh)"
	@echo "make dmg-check   mount it and prove the app runs its bundled brain (scripts/check_dmg.sh)"
	@echo "make reinstall   rebuild and reinstall Rashy.app on this Mac (scripts/reinstall_macos.sh)"
	@echo "make safechat    build the SafeChat E2E fixture app (scripts/build_safechat.sh)"
	@echo "make verify-flow check the open, type, send and close flow in history.json (scripts/verify_flow.py)"
	@echo "make bench-speed end of speech to feedback, first action and written answer, offline (scripts/bench_speed.py)"
	@echo "make bench-report  BENCHMARKS.md from the raw runs in benchmarks/ (scripts/bench_report.py)"
	@echo "make test        Python tests and Swift tests"
	@echo "make ci          the merge gate: lint, schema, tests with coverage, Swift, security (what CI runs)"
	@echo "make fmt         format Python (ruff) and apply safe lint fixes"
	@echo "make clean       remove .venv and build output"

app:
	RASHY_SIGNING=stable scripts/install.sh

app-debug:
	RASHY_SIGNING=stable scripts/install.sh --debug

# The old name: make app is stable now (public #831).
app-stable: app

app-adhoc:
	RASHY_SIGNING=adhoc scripts/install.sh

# Removes only what app/scripts/local-identity.sh made. macOS then asks for
# the permissions again after the next build.
forget-signing:
	-security delete-keychain "$(HOME)/Library/Keychains/rashy-signing.keychain-db"
	rm -f "$(HOME)/Library/Application Support/Rashy/signing-keychain.pass"
	@echo "Removed the local signing identity. The next make app creates a new one, or use make app-adhoc."

brain-only:
	scripts/install.sh --brain

open:
	open app/build/Rashy.app

$(PY):
	scripts/install.sh --brain

brain: $(PY)
	$(CLI) serve

doctor: $(PY)
	$(CLI) doctor

demo: $(PY)
	$(CLI) run --provider fake:demo --decider local --text "show me a dry run"

dmg:
	scripts/build_dmg.sh

dmg-check:
	scripts/check_dmg.sh

reinstall:
	scripts/reinstall_macos.sh

safechat:
	scripts/build_safechat.sh

verify-flow: $(PY)
	$(PY) scripts/verify_flow.py SafeChat

test: test-python test-swift

test-python: $(PY)
	$(PY) -m pip install --quiet --disable-pip-version-check -e '.[dev]' 2>/dev/null || uv pip install --quiet --python $(PY) -e '.[dev]'
	$(PY) -m pytest -p no:cacheprovider

test-swift:
	app/scripts/test.sh

clean:
	rm -rf .venv app/build app/.build build/dmg dist

# ---------------------------------------------------------------- test helpers
# `make venv` builds .venv for tests only; scripts/install.sh --brain makes the
# one the installed app uses.
.PHONY: venv test-protocol

venv:
	@if [ ! -x $(PY) ]; then if command -v uv >/dev/null 2>&1; then uv venv --quiet --python ">=3.11" .venv; else python3 -m venv .venv; fi; fi
	@if command -v uv >/dev/null 2>&1; then uv pip install --quiet --python $(PY) -e '.[dev]'; else $(PY) -m pip install --quiet --disable-pip-version-check -e '.[dev]'; fi

test-protocol: venv
	$(PY) -m pytest -p no:cacheprovider tests/test_protocol_spec.py
	app/scripts/test.sh --filter ProtocolSpecTests

# ---------------------------------------------------------------- CI gate (CONTRIBUTING.md: The merge gate)
# `make ci` runs what CI runs, in this order, and stops at the first problem.
# Each CI job runs one of the ci-* targets below.
# Tools are pinned and checksum-verified into .tools/ by scripts/ci/tools.sh.
TOOLS_BIN := .tools/bin
TPY := .tools/venv/bin
# Line coverage of the brain was 81.11% on 15 Dec 2026; the floor sits one
# point under it. Raise it when coverage goes up, never lower it.
COV_FAIL_UNDER := 80.11
# Own temp folder: the shared system one is cleaned up by other pytest runs on
# the same machine, which fails tests at setup.
PYTEST_ARGS := -p no:cacheprovider --basetemp .scratch/pytest-tmp
# These scans only use the standard library. Prefer an existing project
# interpreter, or the Python 3.11+ selected by the standalone CI job.
GATE_PY = $(firstword $(wildcard $(PY)) $(wildcard $(TPY)/python) python3)
LEAK_SCAN = $(GATE_PY) scripts/ci/gate.py leaks

.PHONY: ci tools fmt ci-lint ci-style ci-types ci-schema ci-python ci-swift ci-swift-lint ci-security ci-secrets ci-deps ci-workflows ci-leaks ci-conflicts

ci: ci-lint ci-schema ci-python ci-swift ci-security
	@echo "make ci: PASS"

CI_TOOLS := tools-python tools-gitleaks tools-actionlint
.PHONY: $(CI_TOOLS)
tools: $(CI_TOOLS)

$(CI_TOOLS):
	@scripts/ci/tools.sh $(@:tools-%=%)

fmt: tools-python
	$(TPY)/ruff check --fix .
	$(TPY)/ruff format .

# Lint: ruff (rules in pyproject.toml), ruff format; mypy reports only.
ci-lint: ci-style ci-types

ci-style: tools-python venv
	$(TPY)/ruff check .
	$(TPY)/ruff format --check .

ci-types: tools-python venv
	@n=$$($(TPY)/mypy --python-executable $(PY) 2>&1 | grep -c ': error:' || true); \
		echo "mypy (report only, not a gate yet): $$n error(s) in src/"

# The protocol schema is valid JSON Schema and every example in it validates,
# and the brain's frames match it (tests/test_protocol_spec.py).
ci-schema: venv
	@mkdir -p .scratch  # --basetemp's parent: a fresh checkout has no .scratch yet
	$(PY) -m pytest $(PYTEST_ARGS) tests/test_protocol_spec.py

ci-python: venv
	@mkdir -p .scratch/coverage  # also --basetemp's parent (.scratch)
	$(PY) -m coverage run -m pytest $(PYTEST_ARGS)
	@echo "line coverage (%), floor $(COV_FAIL_UNDER):"
	$(PY) -m coverage report --format=total --fail-under=$(COV_FAIL_UNDER)

# A bare @State attribute fails to build with the macOS 27 SDK under Command
# Line Tools (it is a macro there whose plugin ships only with Xcode, #386).
# Views use @ViewState (app/Sources/*/ViewState.swift) instead. Catches
# @State, @SwiftUI.State and @State<...>; comment lines are skipped.
ci-swift-lint:
	@if grep -rnE '@(SwiftUI\.)?State([^A-Za-z0-9_]|$$)' app/Sources app/Tests | grep -vE '^[^:]+:[0-9]+:[[:space:]]*//'; then \
		echo "bare @State found: use @ViewState instead (#386)"; exit 1; fi

ci-swift: ci-swift-lint
	swift build --package-path app && app/scripts/test.sh

ci-security: ci-secrets ci-deps ci-workflows ci-leaks ci-conflicts

# Secrets anywhere in the git history (.gitleaksignore lists the reviewed false positives).
ci-secrets: tools-gitleaks
	$(TOOLS_BIN)/gitleaks detect --source . --no-banner --redact --exit-code 1

# Reviewed exceptions for pip-audit: each ignore names one advisory and why;
# any other advisory fails the gate.
#   CVE-2026-137940 (GHSA-rr9w-vmjp-9cg9, pillow 13.0.0): no fixed release on
#   PyPI yet; 13.0.0 is the latest and OSV lists last_affected 13.0.0. The
#   crash needs an ImageMath divide or modulo with a -1 operand on a crafted
#   mode-I image, and Rashy only resizes, compares and JPEG-encodes the screen
#   frames it captures itself (src/rashy/capture/gate.py), never ImageMath.
#   Remove this ignore when a fixed pillow release is pinned.
PIP_AUDIT_IGNORE := --ignore-vuln CVE-2026-137940

# Known vulnerabilities: every exact Python pin (pyproject.toml, all extras),
# the DMG's hashed brain lock, the CI tools' lock.
ci-deps: tools-python
	$(TPY)/python scripts/ci/gate.py pins --out .scratch/ci/pins.txt
	$(TPY)/pip-audit --strict --progress-spinner off --no-deps --disable-pip $(PIP_AUDIT_IGNORE) -r .scratch/ci/pins.txt
	@if [ -f scripts/brain-lock.txt ]; then \
		$(TPY)/pip-audit --strict --progress-spinner off --require-hashes --disable-pip $(PIP_AUDIT_IGNORE) -r scripts/brain-lock.txt; fi
	$(TPY)/pip-audit --strict --progress-spinner off --require-hashes --disable-pip $(PIP_AUDIT_IGNORE) -r scripts/ci/requirements-tools.txt

# Workflows: actionlint, zizmor, and our policy (no pull_request_target,
# actions pinned by commit, read-only token by default, a timeout on every
# job, no continue-on-error).
ci-workflows: tools-python tools-actionlint
	@sh scripts/ci/test_tools.sh
	$(TOOLS_BIN)/actionlint
	$(TPY)/zizmor --no-progress --min-severity low .github
	$(TPY)/python scripts/ci/gate.py workflows

ci-leaks:
	$(LEAK_SCAN)

# Merge conflict markers in any tracked text file, docs/ included (stdlib only).
ci-conflicts:
	$(GATE_PY) scripts/ci/gate.py conflicts

# End of speech to feedback, first action and first written answer, offline:
# fake model, fixture audio, a simulated FixtureApp, fixed seed.
# ARGS="--runs 5 --scenario search" for a quick look, ARGS="--replay" for the endpoint only.
.PHONY: bench-speed
bench-speed: venv
	$(PY) scripts/bench_speed.py $(ARGS)

# BENCHMARKS.md, rendered from the raw runs in benchmarks/ (never edit it by hand).
.PHONY: bench-report
bench-report: venv
	$(PY) scripts/bench_report.py

