# HaoLink C library host tests: every vector, device behaviour, random input.
#   make -C c/tests          build with sanitizers and run
#   make -C c/tests clean
CC ?= cc
ROOT := ../..
BUILD := build
CFLAGS := -std=c99 -Wall -Wextra -Wpedantic -Werror -Wshadow -Wconversion -O1 -g \
          -fsanitize=address,undefined -fno-sanitize-recover=all -fno-omit-frame-pointer
CPPFLAGS := -I.. -I$(BUILD)
LIB_SOURCES := ../haolink_frame.c ../haolink_device.c
TEST_SOURCES := test_main.c test_vectors.c test_device.c
VECTORS := $(wildcard $(ROOT)/vectors/*.json)

.PHONY: all run clean
all: run $(BUILD)/stream_dump

$(BUILD)/vectors_data.h: $(VECTORS) $(ROOT)/tools/vectors_to_c.py $(ROOT)/schema/core.toml
	python3 $(ROOT)/tools/vectors_to_c.py $@

$(BUILD)/test_haolink: $(LIB_SOURCES) $(TEST_SOURCES) $(wildcard ../*.h) test_check.h $(BUILD)/vectors_data.h
	$(CC) $(CFLAGS) $(CPPFLAGS) $(LIB_SOURCES) $(TEST_SOURCES) -o $@

# Used by the Rust cross-check (host/tests/cross_check.rs).
$(BUILD)/stream_dump: stream_dump.c ../haolink_frame.c ../haolink_frame.h
	mkdir -p $(BUILD)
	$(CC) $(CFLAGS) $(CPPFLAGS) stream_dump.c ../haolink_frame.c -o $@

run: $(BUILD)/test_haolink
	./$(BUILD)/test_haolink

clean:
	rm -rf $(BUILD)
