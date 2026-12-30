BIN      := qrouton
GPUI     := qrouton-gpui
EVAL     := qrouton-eval
BINDIR   ?= $(HOME)/.local/bin
FRONTEND := internal/desktop/frontend
PAGES    := internal/desktop/assets/index.html internal/desktop/assets/notes/index.html
BRIDGE   := internal/desktop/frontend/src/lib/bridge/generated.js
PALETTE  := internal/desktop/frontend/tests/theme.css
SHARE    := internal/share/assets/share.js
PROTOGEN := internal/api/gen
PROBE    := probe/target/debug/qrouton-probe
BUF_VERSION := v1.75.0
BUF      := go run github.com/bufbuild/buf/cmd/buf@$(BUF_VERSION)
VERSION  ?=
# Package metadata demands a number. The binary names a release only when given one.
RELEASE  := $(VERSION:v%=%)
ifeq ($(VERSION),)
override VERSION := 0.0.0
endif
BUILD_NUMBER ?= 1
SIGN_IDENTITY ?= -
MACOSX_DEPLOYMENT_TARGET ?= 26.0
export VERSION RELEASE BUILD_NUMBER SIGN_IDENTITY MACOSX_DEPLOYMENT_TARGET
BOUND    := $(wildcard internal/api/*.go internal/config/*.go internal/desktop/*.go internal/core/*.go internal/status/*.go internal/kinds/*.go internal/theme/*.go internal/workbench/*.go internal/session/*.go internal/github/*.go internal/assembly/*.go internal/placement/*.go internal/vault/*.go internal/desktop/bridge/*.go prompts/*.go)
SOURCES  := $(wildcard $(FRONTEND)/*.html $(FRONTEND)/*.js $(FRONTEND)/*/index.html) \
            $(shell find $(FRONTEND)/src -type f 2>/dev/null)

.PHONY: help build eval front front-check probe-check comment-check proto proto-check test race vet fmt check ci app app-check archive cask-minimum deb deb-check headless headless-check install uninstall clean distclean
.PHONY: gpui-build server-build server-binary gpui-boundary-check gpui-check gpui-crash-check gpui-run

help:
	@echo 'make build         build ./qrouton'
	@echo 'make gpui-build    build ./$(GPUI), the window that ./$(BIN) opens'
	@echo 'make server-build  build ./qrouton-server without a window'
	@echo 'make gpui-run      open GPUI with a disposable workbench'
	@echo 'make gpui-check    run GPUI and private daemon tests'
	@echo 'make gpui-crash-check  kill a private daemon and watch a window bring it back'
	@echo 'make gpui-captures draw the GPUI screens offscreen into CAPTURES'
	@echo 'make install       build and copy $(BIN) and $(GPUI) to BINDIR ($(BINDIR))'
	@echo 'make uninstall     remove $(BIN) and $(GPUI) from BINDIR ($(BINDIR))'
	@echo 'make check         run every check that needs no Docker or Rust'
	@echo 'make ci            run what CI runs on Linux, except the .deb; needs Rust and Docker'
	@echo 'make app           package the macOS app into dist'
	@echo 'make deb           package for Ubuntu into dist; needs Ubuntu 24.04'
	@echo 'make headless      build the static Linux binaries, with no window, into dist'
	@echo 'make clean         remove what these targets build'
	@echo 'make distclean     clean, and remove node_modules'
	@echo
	@echo 'Set VERSION=1.2.3 to package a release.'
	@echo
	@echo 'Used by CI and other targets:'
	@echo '  app-check archive cask-minimum comment-check deb-check eval fmt front front-check headless-check'
	@echo '  gpui-boundary-check probe-check proto proto-check race server-binary test vet'

# The embedded asset tree is generated, and //go:embed fails to compile against
# a directory with nothing in it — so every Go target below depends on `front`.
front: $(PAGES) $(SHARE)

# The page calls the workbench by name, and the names are Go's. Generated before
# the pages that import them, so a rename cannot reach a build.
$(BRIDGE): $(BOUND) go.mod
	go generate ./internal/desktop/bridge/

# The fixture pages run under Vite, where no workbench serves the palette.
# The bridge generator writes both files; avoid bumping $(BRIDGE) again.
$(PALETTE): $(BRIDGE)
	@test -f $@ || go generate ./internal/desktop/bridge/

$(FRONTEND)/node_modules: $(FRONTEND)/package-lock.json
	cd $(FRONTEND) && npm ci
	touch $@

$(PAGES): $(FRONTEND)/node_modules $(BRIDGE) $(SOURCES)
	cd $(FRONTEND) && npm run build

# The shared page carries its fonts, so it is built apart from the workbench's
# own pages, which are served theirs.
$(SHARE): $(FRONTEND)/node_modules $(BRIDGE) $(SOURCES)
	cd $(FRONTEND) && npm run build:share

build: front
	go build -o $(BIN) .

server-build: $(SHARE)
	$(MAKE) server-binary

server-binary:
	CGO_ENABLED=0 go build -tags headless -o qrouton-server .

gpui-boundary-check: $(SHARE)
	QROUTON_BUILD="$$(git rev-parse HEAD)" ./build/gpui-boundary.sh

gpui-build:
	cd desktop && QROUTON_BUILD="$${QROUTON_BUILD:-$$(git rev-parse HEAD)}" cargo build --locked --release
	install -m 755 desktop/target/release/$(GPUI) ./$(GPUI).new
	mv -f ./$(GPUI).new ./$(GPUI)

app: front
	./build/macos/package.sh

app-check: app
	./build/macos/verify.sh dist/qrouton.app

archive:
	./build/macos/archive.sh

cask-minimum:
	./build/macos/cask-minimum.sh "$(CASK)"

deb:
	./build/linux/package.sh --check
	$(MAKE) front
	./build/linux/package.sh

deb-check: deb
	@version=$${VERSION#v}; ./build/linux/verify.sh "dist/qrouton_$${version}_amd64.deb"

# No window, so no page and no desktop libraries. Shared pages still carry theirs.
headless: $(SHARE)
	./build/linux/headless.sh

headless-check: headless
	./build/linux/verify-headless.sh

eval:
	go build -o $(EVAL) ./cmd/$(EVAL)

test: front
	go test ./...

race: front
	./build/test-race.sh

vet: front
	go vet ./...
	go vet -tags headless .

fmt:
	gofmt -w .

# A component's props are a contract with the screen that draws it, and a
# bundler will happily ship a page that passes the wrong ones.
front-check: $(FRONTEND)/node_modules $(PALETTE)
	cd $(FRONTEND) && npm run check && npm run test:unit && npm run test:browser

# The plugins are go.mod tools, so they match the runtime the generated code links.
proto:
	@bin=$$(mktemp -d); trap 'rm -rf "$$bin"' EXIT; \
	go build -o "$$bin/" google.golang.org/protobuf/cmd/protoc-gen-go google.golang.org/grpc/cmd/protoc-gen-go-grpc && \
	PATH="$$bin:$$PATH" $(BUF) generate

proto-check:
	$(BUF) lint
	@before=$$(find $(PROTOGEN) -type f | sort | xargs sha256sum); \
	$(MAKE) -s proto || exit $$?; \
	after=$$(find $(PROTOGEN) -type f | sort | xargs sha256sum); \
	test "$$before" = "$$after" || { echo "$(PROTOGEN) is stale: run make proto"; exit 1; }

# go test passes a skipped or missing test, so the run must name each one it ran.
probe-check: front
	cargo test --locked --manifest-path probe/Cargo.toml
	cargo build --locked --manifest-path probe/Cargo.toml
	QROUTON_TEST_PROBE="$(CURDIR)/$(PROBE)" go test -count=1 -v -run '^(TestRustProbe|TestDaemonSurvivesDesktop)$$' ./internal/desktop . > $(PROBE).log 2>&1; \
	status=$$?; cat $(PROBE).log; test $$status -eq 0 && \
	grep -q '^--- PASS: TestRustProbe ' $(PROBE).log && grep -q '^--- PASS: TestDaemonSurvivesDesktop ' $(PROBE).log

gpui-check: $(SHARE)
	@if [ "$$(uname -s)" = Darwin ]; then \
		features=$$(cd desktop && cargo tree --locked -e features -i gpui_platform_macos) || exit $$?; \
		printf '%s\n' "$$features" | grep -Fq 'gpui_platform_macos feature "font-kit"' || \
			{ echo "GPUI macOS needs font-kit to render text"; exit 1; }; \
	fi
	cd desktop && cargo test --locked --lib --bins --examples --test interactions --test artifacts --test slides
	CGO_ENABLED=0 QROUTON_TEST_GPUI=check go test -tags headless -count=1 -v -run '^TestGPUIIntegration$$' . > desktop/target/check.log 2>&1; \
	status=$$?; cat desktop/target/check.log; test $$status -eq 0 && grep -q '^--- PASS: TestGPUIIntegration ' desktop/target/check.log

gpui-crash-check: front
	@mkdir -p desktop/target
	QROUTON_TEST_GPUI=crash go test -count=1 -v -run '^TestGPUICrash$$' . > desktop/target/crash.log 2>&1; \
	status=$$?; cat desktop/target/crash.log; test $$status -eq 0 && grep -q '^--- PASS: TestGPUICrash ' desktop/target/crash.log

.PHONY: gpui-captures
gpui-captures: CAPTURES ?= $(CURDIR)/desktop/target/captures
gpui-captures:
	cd desktop && env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS QROUTON_CAPTURES="$(abspath $(CAPTURES))" \
		cargo test --locked --lib captures -- --ignored

gpui-run: front
	cd desktop && cargo build --locked
	QROUTON_GPUI_REPEAT="$(REPEAT)" QROUTON_TEST_GPUI=run go test -timeout 0 -count=1 -v -run '^TestGPUIIntegration$$' .

comment-check: $(FRONTEND)/node_modules
	go run ./cmd/commentdiscipline -policy comment-discipline.json -root .
	cd $(FRONTEND) && npm run test:comments && npm run check:comments

# The pre-handoff gate from AGENTS.md. gofmt -l reports rather than exits, so
# it is asserted empty here.
check: proto-check comment-check race vet build front-check
	@test -z "$$(gofmt -l .)" || { echo "gofmt:"; gofmt -l .; exit 1; }
	git diff --check

# The .deb can only be built on Ubuntu 24.04, so its check is left to CI.
ci: check probe-check headless-check
	go test -tags headless -run '^(TestHeadless|TestHelpListsOnlyWhatIsPublic)' .

# Running sessions keep a copy of the build that started them.
install: build gpui-build
	mkdir -p "$(BINDIR)"
	install -m 755 $(BIN) $(GPUI) "$(BINDIR)/"

uninstall:
	rm -f "$(BINDIR)/$(BIN)" "$(BINDIR)/$(GPUI)"

clean:
	rm -f $(BIN) $(EVAL) qrouton-server $(GPUI) $(GPUI).new
	rm -rf internal/desktop/assets internal/share/assets $(PALETTE) dist probe/target desktop/target

distclean: clean
	rm -rf $(FRONTEND)/node_modules
