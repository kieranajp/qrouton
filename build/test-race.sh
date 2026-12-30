#!/usr/bin/env bash
set -euo pipefail

case " ${GORACE:-} " in
*' atexit_sleep_ms='*) ;;
*)
	if [ -n "${GORACE:-}" ]; then
		export GORACE="atexit_sleep_ms=0 $GORACE"
	else
		export GORACE="atexit_sleep_ms=0"
	fi
	;;
esac

go_flags=()
shard_flags=()
has_timeout=0
verbose=0

while [ "$#" -gt 0 ]; do
	case "$1" in
	-v)
		verbose=1
		go_flags+=("$1")
		shard_flags+=("-test.v")
		;;
	-short)
		go_flags+=("$1")
		shard_flags+=("-test.short")
		;;
	-failfast)
		go_flags+=("$1")
		shard_flags+=("-test.failfast")
		;;
	-count=*)
		go_flags+=("$1")
		shard_flags+=("-test.count=${1#-count=}")
		;;
	-count)
		if [ "$#" -lt 2 ]; then
			echo "build/test-race.sh: -count requires an argument" >&2
			exit 2
		fi
		go_flags+=("$1" "$2")
		shard_flags+=("-test.count=$2")
		shift
		;;
	-timeout=*)
		has_timeout=1
		go_flags+=("$1")
		shard_flags+=("-test.timeout=${1#-timeout=}")
		;;
	-timeout)
		if [ "$#" -lt 2 ]; then
			echo "build/test-race.sh: -timeout requires an argument" >&2
			exit 2
		fi
		has_timeout=1
		go_flags+=("$1" "$2")
		shard_flags+=("-test.timeout=$2")
		shift
		;;
	-test.run|-test.run=*)
		echo "build/test-race.sh: -test.run is not supported with sharding; run go test -race directly" >&2
		exit 2
		;;
	-test.v|-test.v=true)
		verbose=1
		go_flags+=("$1")
		shard_flags+=("$1")
		;;
	-test.timeout=*)
		has_timeout=1
		go_flags+=("$1")
		shard_flags+=("$1")
		;;
	-test.timeout)
		if [ "$#" -lt 2 ]; then
			echo "build/test-race.sh: -test.timeout requires an argument" >&2
			exit 2
		fi
		has_timeout=1
		go_flags+=("$1" "$2")
		shard_flags+=("$1" "$2")
		shift
		;;
	-test.*)
		go_flags+=("$1")
		shard_flags+=("$1")
		;;
	*)
		echo "build/test-race.sh: unsupported argument: $1" >&2
		exit 2
		;;
	esac
	shift
done

if [ "$has_timeout" -eq 0 ]; then
	shard_flags+=("-test.timeout=10m")
fi

root_pkg=$(go list .)
pkg_list=$(go list ./...)
slow_pkgs=(
	"$root_pkg/internal/diagram"
	"$root_pkg/internal/api"
	"$root_pkg/internal/link"
	"$root_pkg/internal/core"
	"$root_pkg/internal/desktop"
)
non_root_first=()
non_root_rest=()
for slow in "${slow_pkgs[@]}"; do
	while IFS= read -r pkg; do
		if [ "$pkg" = "$slow" ]; then
			non_root_first+=("$pkg")
			break
		fi
	done <<< "$pkg_list"
done
while IFS= read -r pkg; do
	if [ -z "$pkg" ] || [ "$pkg" = "$root_pkg" ]; then
		continue
	fi
	case "$pkg" in
	*/node_modules/*) continue ;;
	esac
	is_slow=0
	for slow in "${slow_pkgs[@]}"; do
		if [ "$pkg" = "$slow" ]; then
			is_slow=1
			break
		fi
	done
	if [ "$is_slow" -eq 0 ]; then
		non_root_rest+=("$pkg")
	fi
done <<< "$pkg_list"
non_root=("${non_root_first[@]+"${non_root_first[@]}"}" "${non_root_rest[@]+"${non_root_rest[@]}"}")

if [ "${#non_root[@]}" -gt 0 ]; then
	go test -race "${go_flags[@]+"${go_flags[@]}"}" "${non_root[@]}"
fi

tmp=$(mktemp -d)
pids=()
cleanup() {
	for pid in "${pids[@]+"${pids[@]}"}"; do
		if [ -n "$pid" ]; then
			kill -- "-$pid" 2>/dev/null || kill "$pid" 2>/dev/null || true
		fi
	done
	rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

bin="$tmp/qrouton.test"
go test -race -c -o "$bin" .

unhandled=$("$bin" -test.list='^(Example|Fuzz)')
if [ -n "$unhandled" ]; then
	echo "build/test-race.sh: root package contains unhandled Example or Fuzz tests:" >&2
	printf '%s\n' "$unhandled" >&2
	exit 1
fi

raw_tests=$("$bin" -test.list='^Test')
test_list=$(printf '%s\n' "$raw_tests" | LC_ALL=C sort)
tests=()
while IFS= read -r name; do
	if [ -n "$name" ]; then
		tests+=("$name")
	fi
done <<< "$test_list"

total_tests="${#tests[@]}"
if [ "$total_tests" -eq 0 ]; then
	echo "build/test-race.sh: no root tests found" >&2
	exit 1
fi

cpus=$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)
shards=4
case "$cpus" in
''|*[!0-9]*) ;;
*)
	if [ "$cpus" -gt 0 ] && [ "$cpus" -lt "$shards" ]; then
		shards="$cpus"
	fi
	;;
esac
case "${GOMAXPROCS:-}" in
''|*[!0-9]*) ;;
*)
	if [ "$GOMAXPROCS" -gt 0 ] && [ "$GOMAXPROCS" -lt "$shards" ]; then
		shards="$GOMAXPROCS"
	fi
	;;
esac
if [ "$shards" -gt "$total_tests" ]; then
	shards="$total_tests"
fi

# Partition sorted test names round-robin across shards.
shard_patterns=()
shard_counts=()
i=0
while [ "$i" -lt "$shards" ]; do
	shard_patterns+=("")
	shard_counts+=(0)
	i=$((i + 1))
done

idx=0
while [ "$idx" -lt "$total_tests" ]; do
	s=$((idx % shards))
	name="${tests[$idx]}"
	if [ -z "${shard_patterns[$s]}" ]; then
		shard_patterns[$s]="$name"
	else
		shard_patterns[$s]="${shard_patterns[$s]}|$name"
	fi
	shard_counts[$s]=$((shard_counts[$s] + 1))
	idx=$((idx + 1))
done

# Job control keeps SIGINT/SIGQUIT at SIG_DFL for background shards, and each
# shard gets a hard-linked binary path so per-binary link tracking stays isolated.
set -m
i=0
while [ "$i" -lt "$shards" ]; do
	shard_bin="$tmp/qrouton-shard-$i.test"
	ln "$bin" "$shard_bin" 2>/dev/null || cp "$bin" "$shard_bin"
	pattern="${shard_patterns[$i]}"
	log="$tmp/shard-$i.log"
	meta="$tmp/shard-$i.meta"
	(
		start=$SECONDS
		status=0
		"$shard_bin" -test.run="^(${pattern})$" "${shard_flags[@]+"${shard_flags[@]}"}" </dev/null >"$log" 2>&1 || status=$?
		elapsed=$((SECONDS - start))
		printf '%d %d\n' "$status" "$elapsed" >"$meta"
		exit "$status"
	) &
	pids+=("$!")
	i=$((i + 1))
done
set +m

failed=0
i=0
while [ "$i" -lt "$shards" ]; do
	if ! wait "${pids[$i]}"; then
		failed=1
	fi
	pids[$i]=""
	status=1
	elapsed=0
	if [ -f "$tmp/shard-$i.meta" ]; then
		read -r status elapsed <"$tmp/shard-$i.meta"
	fi
	label="shard $((i + 1))/$shards, ${shard_counts[$i]} tests"
	if [ "$status" -eq 0 ]; then
		printf 'ok  \t%s (%s)\t%ds\n' "$root_pkg" "$label" "$elapsed"
		if [ "$verbose" -eq 1 ]; then
			cat "$tmp/shard-$i.log"
		fi
	else
		printf 'FAIL\t%s (%s)\t%ds\n' "$root_pkg" "$label" "$elapsed"
		cat "$tmp/shard-$i.log"
	fi
	i=$((i + 1))
done

exit "$failed"
