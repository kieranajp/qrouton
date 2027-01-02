BIN      := qrouton
WINDOW   := qrouton-window
EVAL     := qrouton-eval
BINDIR   ?= $(HOME)/.local/bin
# qrouton looks for its window here, off PATH.
LIBDIR    = $(BINDIR)/../lib/qrouton
PROTOGEN := internal/api/gen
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

.PHONY: help build eval comment-check proto proto-check test race vet fmt check ci app app-check archive cask-minimum deb deb-check headless headless-check install uninstall clean
.PHONY: window-build window-check window-crash-check window-run

help:
	@echo 'make build         build ./qrouton'
	@echo 'make window-build  build ./$(WINDOW), the window that ./$(BIN) opens'
	@echo 'make window-run    open the window with a disposable workbench'
	@echo 'make window-check  run the Rust tests and private daemon tests'
	@echo 'make window-crash-check  kill a private daemon and watch a window bring it back'
	@echo 'make window-captures draw the screens offscreen into CAPTURES'
	@echo 'make install       build, copy $(BIN) to BINDIR ($(BINDIR)) and $(WINDOW) to BINDIR/../lib/qrouton'
	@echo 'make uninstall     remove what install put there'
	@echo 'make check         run every check that needs no Docker or Rust'
	@echo 'make ci            run what CI runs on Linux, except the .deb; needs Rust and Docker'
	@echo 'make app           package the macOS app into dist'
	@echo 'make deb           package for Ubuntu into dist; needs Ubuntu 24.04'
	@echo 'make headless      build the static Linux binaries, with no window, into dist'
	@echo 'make clean         remove what these targets build'
	@echo
	@echo 'Set VERSION=1.2.3 to package a release.'
	@echo
	@echo 'Used by CI and other targets:'
	@echo '  app-check archive cask-minimum comment-check deb-check eval fmt headless-check'
	@echo '  proto proto-check race test vet'

build:
	CGO_ENABLED=0 go build -o $(BIN) .

# The launcher gives the label, as a changed checkout adds a digest of the launcher to it.
window-build: build
	label=$${QROUTON_BUILD:-$$(./$(BIN) internal build)} && \
	cd desktop && QROUTON_BUILD="$$label" cargo build --locked --release
	install -m 755 desktop/target/release/$(WINDOW) ./$(WINDOW).new
	mv -f ./$(WINDOW).new ./$(WINDOW)

app:
	./build/macos/package.sh

app-check: app
	./build/macos/verify.sh dist/qrouton.app

archive:
	./build/macos/archive.sh

cask-minimum:
	./build/macos/cask-minimum.sh "$(CASK)"

deb:
	./build/linux/package.sh

deb-check: deb
	@version=$${VERSION#v}; ./build/linux/verify.sh "dist/qrouton_$${version}_amd64.deb"

headless:
	./build/linux/headless.sh

headless-check: headless
	./build/linux/verify-headless.sh

eval:
	go build -o $(EVAL) ./cmd/$(EVAL)

test:
	go test ./...

race:
	./build/test-race.sh

vet:
	CGO_ENABLED=0 go vet ./...

fmt:
	gofmt -w .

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

# go test passes a skipped or missing test, so the run must name the one it ran.
window-check:
	@if [ "$$(uname -s)" = Darwin ]; then \
		features=$$(cd desktop && cargo tree --locked -e features -i gpui_platform_macos) || exit $$?; \
		printf '%s\n' "$$features" | grep -Fq 'gpui_platform_macos feature "font-kit"' || \
			{ echo "GPUI macOS needs font-kit to render text"; exit 1; }; \
	fi
	cd desktop && cargo test --locked --lib --bins --examples --test interactions --test artifacts --test slides
	CGO_ENABLED=0 QROUTON_TEST_GPUI=check go test -count=1 -v -run '^TestGPUIIntegration$$' . > desktop/target/check.log 2>&1; \
	status=$$?; cat desktop/target/check.log; test $$status -eq 0 && grep -q '^--- PASS: TestGPUIIntegration ' desktop/target/check.log

window-crash-check:
	@mkdir -p desktop/target
	QROUTON_TEST_GPUI=crash go test -count=1 -v -run '^TestGPUICrash$$' . > desktop/target/crash.log 2>&1; \
	status=$$?; cat desktop/target/crash.log; test $$status -eq 0 && grep -q '^--- PASS: TestGPUICrash ' desktop/target/crash.log

.PHONY: window-captures
window-captures: CAPTURES ?= $(CURDIR)/desktop/target/captures
window-captures:
	cd desktop && env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS QROUTON_CAPTURES="$(abspath $(CAPTURES))" \
		cargo test --locked --lib captures -- --ignored

window-run:
	cd desktop && cargo build --locked
	QROUTON_GPUI_REPEAT="$(REPEAT)" QROUTON_TEST_GPUI=run go test -timeout 0 -count=1 -v -run '^TestGPUIIntegration$$' .

comment-check:
	go run ./cmd/commentdiscipline -policy comment-discipline.json -root .

# The pre-handoff gate from AGENTS.md. gofmt -l reports rather than exits, so
# it is asserted empty here.
check: proto-check comment-check race vet build
	@test -z "$$(gofmt -l .)" || { echo "gofmt:"; gofmt -l .; exit 1; }
	git diff --check

# The .deb can only be built on Ubuntu 24.04, so its check is left to CI.
ci: check headless-check

# Running sessions keep a copy of the build that started them.
install: build window-build
	mkdir -p "$(BINDIR)" "$(LIBDIR)"
	install -m 755 $(WINDOW) "$(LIBDIR)/"
	install -m 755 $(BIN) "$(BINDIR)/"
	rm -f "$(BINDIR)/qrouton-gpui"

uninstall:
	rm -f "$(BINDIR)/$(BIN)" "$(BINDIR)/qrouton-gpui" "$(LIBDIR)/$(WINDOW)"
	if [ -d "$(LIBDIR)" ]; then rmdir "$(LIBDIR)"; fi

clean:
	rm -f $(BIN) $(EVAL) $(WINDOW) $(WINDOW).new
	rm -rf dist desktop/target
