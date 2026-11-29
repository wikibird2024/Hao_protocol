/* Feeds stdin to the C receiver and prints what it finds, for the Rust cross-check
   (host/tests/cross_check.rs): one hex line per frame, then the error counters.

     stream_dump MAX_PAYLOAD PIECE_SIZE < bytes */

#include "haolink_frame.h"

#include <stdio.h>
#include <stdlib.h>

#define INPUT_MAX (1024U * 1024U)
#define BUFFER_MAX (65535U + HAO_LINK_FRAME_OVERHEAD)

static void print_frame(void *context, const uint8_t *frame, size_t frame_len)
{
    size_t i;

    (void)context;
    for (i = 0U; i < frame_len; i++) {
        printf("%02x", frame[i]);
    }
    printf("\n");
}

int main(int argc, char **argv)
{
    static uint8_t input[INPUT_MAX];
    static uint8_t buffer[BUFFER_MAX];
    hao_link_receiver_t receiver;
    size_t input_len;
    size_t piece_size;
    size_t offset;
    unsigned long max_payload;

    if (argc != 3) {
        fprintf(stderr, "usage: stream_dump MAX_PAYLOAD PIECE_SIZE < bytes\n");
        return 2;
    }
    max_payload = strtoul(argv[1], NULL, 0);
    piece_size = (size_t)strtoul(argv[2], NULL, 0);
    if ((piece_size == 0U) || (max_payload > 65535UL) ||
        !HaoLink_ReceiverInit(&receiver, buffer, sizeof(buffer), (uint16_t)max_payload, 1000U)) {
        fprintf(stderr, "bad arguments\n");
        return 2;
    }
    input_len = fread(input, 1U, sizeof(input), stdin);
    for (offset = 0U; offset < input_len; offset += piece_size) {
        size_t len = ((input_len - offset) < piece_size) ? (input_len - offset) : piece_size;

        HaoLink_ReceiverFeed(&receiver, &input[offset], len, 0U, print_frame, NULL);
    }
    printf("crc_errors %lu bad_headers %lu\n", (unsigned long)receiver.crc_errors,
           (unsigned long)receiver.bad_headers);
    return 0;
}
