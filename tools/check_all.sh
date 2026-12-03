#!/usr/bin/env bash
# Every check of the project, in the order of the rules (spec → vectors → code), on one command.
# CI runs it on every push; run it before every commit.
#
#   tools/check_all.sh          all checks (about 1-2 minutes)
#   tools/check_all.sh --long   also fuzz each C target for 10 minutes (nightly)
#
# A step whose tool is missing (clang, tshark, arm-none-eabi-gcc) is reported as SKIPPED, never as passed.
set -uo pipefail
cd "$(dirname "$0")/.."

# Rust builds use only the local package cache by default; CI sets CARGO_FLAGS="" to download.
CARGO_FLAGS="${CARGO_FLAGS---offline}"
FUZZ_SECONDS=0
if [[ "${1:-}" == "--long" ]]; then
    FUZZ_SECONDS=600
fi

passed=()
failed=()
skipped=()

step() {
    local name="$1"
    shift
    printf '\n── %s\n' "$name"
    local output
    output="$(mktemp)"
    if "$@" 2>&1 | tee "$output"; then
        passed+=("$name")
    else
        failed+=("$name")
        annotate_failure "$name" "$output"
    fi
    rm -f "$output"
}

# On GitHub, a failed step's last lines become an error annotation: the job log needs admin
# rights to download, annotations do not.
annotate_failure() {
    [[ -n "${GITHUB_ACTIONS:-}" ]] || return 0
    local title message
    title="$(printf '%s' "$1" | sed 's/%/%25/g; s/:/%3A/g; s/,/%2C/g')"
    message="$(tail -n 25 "$2" | tr -d '\r' | sed 's/%/%25/g' | sed ':a;N;$!ba;s/\n/%0A/g')"
    printf '::error title=%s::%s\n' "$title" "$message"
}

skip() {
    printf '\n── %s: SKIPPED (%s)\n' "$1" "$2"
    skipped+=("$1 ($2)")
}

has() {
    command -v "$1" >/dev/null 2>&1
}

# Flash and RAM of the device library on a small Cortex-M0+, default limits (-Os, no debug).
arm_size() {
    local folder
    folder="$(mktemp -d)"
    arm-none-eabi-gcc -std=c99 -mcpu=cortex-m0plus -mthumb -Os -Wall -Wextra -Werror -Ic \
        -c c/haolink_frame.c -o "$folder/frame.o" &&
        arm-none-eabi-gcc -std=c99 -mcpu=cortex-m0plus -mthumb -Os -Wall -Wextra -Werror -Ic \
            -c c/haolink_device.c -o "$folder/device.o" &&
        arm-none-eabi-size -t "$folder/frame.o" "$folder/device.o"
    local result=$?
    rm -r "$folder"
    return $result
}

step "schema: generated files up to date" python3 tools/haolink_gen.py --check
step "vectors: up to date" python3 tools/make_vectors.py --check
step "tools: unit tests (schema, vectors, Wireshark plugin)" python3 -m unittest discover -s tools
step "model: exchange rules (retries, reply cache)" python3 tools/model_exchange.py
step "C: vectors + device behaviour (sanitizers)" make -s -C c/tests
step "C: fake device builds" make -s -C ports/linux
if has arm-none-eabi-gcc; then
    step "C: builds for Cortex-M0+ (size)" arm_size
else
    skip "C: builds for Cortex-M0+ (size)" "arm-none-eabi-gcc not installed"
fi
if has clang; then
    step "C: fuzz corpus replay" make -s -C c/fuzz replay
    if ((FUZZ_SECONDS > 0)); then
        step "C: fuzz ${FUZZ_SECONDS}s per target" make -s -C c/fuzz run FUZZ_SECONDS="$FUZZ_SECONDS"
    fi
else
    skip "C: fuzz" "clang not installed"
fi
step "Rust: vectors, cross-check with C, end to end, UI" bash -c "cd host && cargo test $CARGO_FLAGS --workspace --quiet"
step "Rust: clippy, no warnings" bash -c "cd host && cargo clippy $CARGO_FLAGS --workspace --all-targets --quiet -- -D warnings"
if ! has tshark; then
    skipped+=("Wireshark plugin test (tshark not installed; the unittest step skipped it)")
fi

printf '\n══ %d passed, %d failed, %d skipped\n' "${#passed[@]}" "${#failed[@]}" "${#skipped[@]}"
for name in "${failed[@]}"; do
    printf '🔴 %s\n' "$name"
done
for name in "${skipped[@]}"; do
    printf '⚪ %s\n' "$name"
done
((${#failed[@]} == 0))
