# Fuzzing the C library with libFuzzer (clang): random input looking for crashes and broken rules.
#   make -C c/fuzz                      build, then run each target for FUZZ_SECONDS (default 60)
#   make -C c/fuzz FUZZ_SECONDS=3600    a long run (nightly)
#   make -C c/fuzz replay               run only the saved corpus (fast; used by tools/check_all.sh)
# Crashes are saved as build/crash-*; replay one with ./build/fuzz_device build/crash-<id>.
SHELL := /bin/bash
CC := clang
ROOT := ../..
BUILD := build
FUZZ_SECONDS ?= 60
CFLAGS := -std=c99 -Wall -Wextra -Werror -Wshadow -Wconversion -O1 -g \
          -fsanitize=fuzzer,address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer
CPPFLAGS := -I.. -I../tests/$(BUILD)
LIB_SOURCES := ../haolink_frame.c ../haolink_device.c
TARGETS := fuzz_receiver fuzz_device
SHOW := grep -E "Done|stat::number_of_executed_units|ERROR|SUMMARY|crash-"

.PHONY: all build run replay clean
all: run

build: $(addprefix $(BUILD)/,$(TARGETS)) $(BUILD)/seeds.stamp

$(BUILD)/%: %.c $(LIB_SOURCES) $(wildcard ../*.h)
	mkdir -p $(BUILD)
	$(CC) $(CFLAGS) $(CPPFLAGS) $< $(LIB_SOURCES) -o $@

# Seeds: every stream and frame vector, so the fuzzer starts from real frames.
$(BUILD)/seeds.stamp: $(wildcard $(ROOT)/vectors/*.json) make_seeds.py
	python3 make_seeds.py $(ROOT)/vectors $(BUILD)/corpus_receiver $(BUILD)/corpus_device
	touch $@

run: build
	cd $(BUILD) && set -o pipefail && ./fuzz_receiver -max_total_time=$(FUZZ_SECONDS) -print_final_stats=1 corpus_receiver 2>&1 | $(SHOW)
	cd $(BUILD) && set -o pipefail && ./fuzz_device -max_total_time=$(FUZZ_SECONDS) -print_final_stats=1 corpus_device 2>&1 | $(SHOW)

replay: build
	cd $(BUILD) && set -o pipefail && ./fuzz_receiver -runs=0 corpus_receiver 2>&1 | $(SHOW)
	cd $(BUILD) && set -o pipefail && ./fuzz_device -runs=0 corpus_device 2>&1 | $(SHOW)

clean:
	$(RM) -r $(BUILD)
