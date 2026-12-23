#!/usr/bin/env bash
set -euo pipefail
IFS=$'\n\t'

# Runs each example twice, once with every device polled on every clock (SIRC_FORCE_EAGER) and once
# normally, and compares the per-clock bus traces. They must be identical: lazy polling is only an
# optimisation. See sirc-vm/design/lazy-synchronisation.md.
#
# An example's `make run` can start the VM more than once (one per hardware configuration, say).
# Each start writes its own numbered trace, and the traces are compared in pairs.
#
# Usage: ./check-lazy-equivalence.sh [example ...]
#   (default: every example with a Makefile except erence and basic-video, which can be named)

cd "$(dirname "$0")"

if [ "$#" -gt 0 ]; then
    EXAMPLES=("$@")
else
    EXAMPLES=()
    for MAKEFILE in */Makefile; do
        EXAMPLE="$(dirname "$MAKEFILE")"
        # Both are too long to trace twice on every run.
        #  - erence plays a whole song, about 49 million clocks. Lazy polling of the audio device
        #    is still compared by audio-sequence and by device-audio's tests.
        #  - basic-video runs about 22 million clocks. The video device is polled every clock in
        #    both runs, so this says little about it. Put it back when the video chip is lazy.
        if [ "$EXAMPLE" = erence ] || [ "$EXAMPLE" = basic-video ]; then
            echo "skip $EXAMPLE (too long; name it to compare it)"
            continue
        fi
        EXAMPLES+=("$EXAMPLE")
    done
fi

WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

# run_traced EXAMPLE TRACE_DIR [env args...]
# SIRC_PRELOAD_STDIN makes terminal input arrive on the same clock every run, and stdin is closed
# so that a recipe that does not pipe anything in gets end of input rather than waiting on a keyboard.
run_traced() {
    local example="$1" trace_dir="$2"
    shift 2
    mkdir -p "$trace_dir"
    if ! env "$@" SIRC_PRELOAD_STDIN=true SIRC_TRACE_DIR="$trace_dir" make -C "$example" run \
        >"$trace_dir.log" 2>&1 </dev/null; then
        echo "FAIL $example: 'make run' failed. Last lines of the log:"
        tail -n 20 "$trace_dir.log"
        exit 1
    fi
    if [ -z "$(ls -A "$trace_dir")" ]; then
        echo "FAIL $example: the run wrote no trace"
        exit 1
    fi
}

# first_difference A B: prints the number of the first clock at which two traces differ, or nothing
# if they are the same. A trace that is a strict prefix of the other differs at the clock after its
# last one.
first_difference() {
    local a="$1" b="$2" report
    if report="$(cmp "$a" "$b" 2>&1)"; then
        return 0
    fi
    if [[ "$report" == *EOF* ]]; then
        local lines_a lines_b
        lines_a="$(wc -l <"$a" | tr -d ' ')"
        lines_b="$(wc -l <"$b" | tr -d ' ')"
        echo $(( (lines_a < lines_b ? lines_a : lines_b) + 1 ))
    else
        echo "$report" | sed -E 's/.*line ([0-9]+).*/\1/'
    fi
}

# line_or_end FILE N: line N of FILE, or a note that the trace had already ended.
line_or_end() {
    local line
    line="$(sed -n "${2}p" "$1")"
    echo "${line:-<the trace ended before this clock>}"
}

for EXAMPLE in "${EXAMPLES[@]}"; do
    if ! grep -q '^run:' "$EXAMPLE/Makefile"; then
        echo "skip $EXAMPLE (it does not run the VM)"
        continue
    fi
    EAGER="$WORK_DIR/$EXAMPLE.eager"
    LAZY="$WORK_DIR/$EXAMPLE.lazy"
    run_traced "$EXAMPLE" "$EAGER" SIRC_FORCE_EAGER=true
    run_traced "$EXAMPLE" "$LAZY" -u SIRC_FORCE_EAGER

    if [ "$(ls "$EAGER" | wc -l)" -ne "$(ls "$LAZY" | wc -l)" ]; then
        echo "FAIL $EXAMPLE: the VM started $(ls "$EAGER" | wc -l | tr -d ' ') times when every device was polled and $(ls "$LAZY" | wc -l | tr -d ' ') times when not"
        exit 1
    fi

    CLOCKS=0
    RUNS=0
    for TRACE in "$EAGER"/*; do
        NAME="$(basename "$TRACE")"
        RUNS=$((RUNS + 1))
        LINE="$(first_difference "$TRACE" "$LAZY/$NAME")"
        if [ -n "$LINE" ]; then
            echo "FAIL $EXAMPLE: VM run $RUNS: the traces first differ at clock $LINE. Running again with every pin written out..."
            run_traced "$EXAMPLE" "$EAGER.full" SIRC_FORCE_EAGER=true SIRC_TRACE_FULL=true
            run_traced "$EXAMPLE" "$LAZY.full" -u SIRC_FORCE_EAGER SIRC_TRACE_FULL=true
            echo "  eager: $(line_or_end "$EAGER.full/$NAME" "$LINE")"
            echo "  lazy:  $(line_or_end "$LAZY.full/$NAME" "$LINE")"
            exit 1
        fi
        CLOCKS=$((CLOCKS + $(wc -l <"$TRACE" | tr -d ' ')))
    done
    echo "ok   $EXAMPLE ($CLOCKS clocks in $RUNS VM runs)"
done
