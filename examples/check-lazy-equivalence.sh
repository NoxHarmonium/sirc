#!/usr/bin/env bash
set -euo pipefail
IFS=$'\n\t'

# Runs each example twice, once with every device polled on every clock (SIRC_FORCE_EAGER) and once
# normally, and compares the per-clock bus traces. They must be identical: lazy polling is only an
# optimisation. See sirc-vm/design/lazy-synchronisation.md.
#
# Usage: ./check-lazy-equivalence.sh [example ...]   (default: every example with a Makefile)

cd "$(dirname "$0")"

if [ "$#" -gt 0 ]; then
    EXAMPLES=("$@")
else
    EXAMPLES=()
    for MAKEFILE in */Makefile; do
        EXAMPLES+=("$(dirname "$MAKEFILE")")
    done
fi

TRACE_DIR="$(mktemp -d)"
trap 'rm -rf "$TRACE_DIR"' EXIT

run_traced() {
    local example="$1" trace="$2" log="$3"
    shift 3
    if ! env "$@" SIRC_TRACE_FILE="$trace" make -C "$example" run >"$log" 2>&1; then
        echo "FAIL $example: 'make run' failed. Last lines of the log:"
        tail -n 20 "$log"
        exit 1
    fi
    if [ ! -s "$trace" ]; then
        echo "FAIL $example: the run wrote no trace"
        exit 1
    fi
}

for EXAMPLE in "${EXAMPLES[@]}"; do
    if ! grep -q '^run:' "$EXAMPLE/Makefile"; then
        echo "skip $EXAMPLE (it does not run the VM)"
        continue
    fi
    EAGER="$TRACE_DIR/$EXAMPLE.eager"
    LAZY="$TRACE_DIR/$EXAMPLE.lazy"
    run_traced "$EXAMPLE" "$EAGER" "$TRACE_DIR/$EXAMPLE.eager.log" SIRC_FORCE_EAGER=true
    run_traced "$EXAMPLE" "$LAZY" "$TRACE_DIR/$EXAMPLE.lazy.log" -u SIRC_FORCE_EAGER
    if cmp -s "$EAGER" "$LAZY"; then
        echo "ok   $EXAMPLE ($(wc -l <"$EAGER" | tr -d ' ') clocks)"
    else
        # cmp exits non-zero because the files differ, which is what we are here to report.
        LINE="$(cmp "$EAGER" "$LAZY" | sed -E 's/.*line ([0-9]+).*/\1/' || true)"
        echo "FAIL $EXAMPLE: the traces first differ at clock $LINE. Running again with every pin written out..."
        run_traced "$EXAMPLE" "$EAGER.full" "$TRACE_DIR/$EXAMPLE.eager.full.log" SIRC_FORCE_EAGER=true SIRC_TRACE_FULL=true
        run_traced "$EXAMPLE" "$LAZY.full" "$TRACE_DIR/$EXAMPLE.lazy.full.log" -u SIRC_FORCE_EAGER SIRC_TRACE_FULL=true
        echo "  eager: $(sed -n "${LINE}p" "$EAGER.full")"
        echo "  lazy:  $(sed -n "${LINE}p" "$LAZY.full")"
        exit 1
    fi
done
