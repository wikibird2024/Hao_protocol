# HaoLink fake device for Linux (TCP). make -C ports/linux; then ./ports/linux/build/fake_device --help-less
CC ?= cc
CFLAGS := -std=c99 -D_POSIX_C_SOURCE=200809L -Wall -Wextra -Wpedantic -Werror -O2 -g
CPPFLAGS := -I../../c
SOURCES := fake_device.c ../../c/haolink_frame.c ../../c/haolink_device.c

.PHONY: all clean
all: build/fake_device

build/fake_device: $(SOURCES) $(wildcard ../../c/*.h)
	mkdir -p build
	$(CC) $(CFLAGS) $(CPPFLAGS) $(SOURCES) -o $@

clean:
	rm -rf build
