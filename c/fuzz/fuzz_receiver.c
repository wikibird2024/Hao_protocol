/* libFuzzer target: the receiver (Part 1 §8) on any bytes.
   Checks, beyond the sanitizers: every frame handed out is whole, checked and within max_payload, and
   cutting the input into pieces never changes what comes out. */

#include "haolink_frame.h"

#include <stdlib.h>
#include <string.h>

#define LARGE_MAX_PAYLOAD 512U
#define BUFFER_SIZE (LARGE_MAX_PAYLOAD + HAO_LINK_FRAME_OVERHEAD)
#define BYTE_TIMEOUT_MS 1000U /* the clock stays at 0, so it never fires here */
#define PIECE_CHOICES 64U

typedef struct {
    uint16_t max_payload;
    uint32_t frame_count;
    uint32_t frames_crc; /* CRC over every frame handed out, in order */
} frame_log_t;

int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size);

static void check_frame(void *context, const uint8_t *frame, size_t frame_len)
{
    frame_log_t *log = (frame_log_t *)context;
    uint16_t length = HaoLink_GetU16(&frame[HAO_LINK_OFFSET_LENGTH]);
    size_t body_len = frame_len - HAO_LINK_CRC_SIZE - HAO_LINK_OFFSET_VERSION;

    if ((frame[0] != HAO_LINK_MAGIC_FIRST) || (frame[1] != HAO_LINK_MAGIC_SECOND) ||
        (frame_len != (size_t)length + HAO_LINK_FRAME_OVERHEAD) || (length > log->max_payload) ||
        (frame[HAO_LINK_OFFSET_VERSION] != HAO_LINK_PROTOCOL_VERSION) ||
        ((frame[HAO_LINK_OFFSET_FLAGS] & HAO_LINK_FLAGS_KIND_MASK) == HAO_LINK_KIND_NOT_USED) ||
        (HaoLink_Crc32(0U, &frame[HAO_LINK_OFFSET_VERSION], body_len) !=
         HaoLink_GetU32(&frame[frame_len - HAO_LINK_CRC_SIZE]))) {
        abort();
    }
    log->frame_count++;
    log->frames_crc = HaoLink_Crc32(log->frames_crc, frame, frame_len);
}

int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size)
{
    static uint8_t whole_buffer[BUFFER_SIZE];
    static uint8_t piece_buffer[BUFFER_SIZE];
    hao_link_receiver_t whole;
    hao_link_receiver_t pieces;
    frame_log_t whole_log;
    frame_log_t piece_log;
    uint16_t max_payload;
    size_t piece_size;
    size_t offset;

    if (size < 2U) {
        return 0;
    }
    piece_size = (size_t)(data[0] % PIECE_CHOICES) + 1U;
    max_payload = ((data[1] & 1U) != 0U) ? (uint16_t)HAO_LINK_MIN_MAX_PAYLOAD : (uint16_t)LARGE_MAX_PAYLOAD;
    data += 2;
    size -= 2U;

    memset(&whole_log, 0, sizeof(whole_log));
    memset(&piece_log, 0, sizeof(piece_log));
    whole_log.max_payload = max_payload;
    piece_log.max_payload = max_payload;
    if (!HaoLink_ReceiverInit(&whole, whole_buffer, sizeof(whole_buffer), max_payload, BYTE_TIMEOUT_MS) ||
        !HaoLink_ReceiverInit(&pieces, piece_buffer, sizeof(piece_buffer), max_payload, BYTE_TIMEOUT_MS)) {
        abort();
    }
    HaoLink_ReceiverFeed(&whole, data, size, 0U, check_frame, &whole_log);
    for (offset = 0U; offset < size; offset += piece_size) {
        size_t len = ((size - offset) < piece_size) ? (size - offset) : piece_size;

        HaoLink_ReceiverFeed(&pieces, &data[offset], len, 0U, check_frame, &piece_log);
    }
    if ((whole_log.frame_count != piece_log.frame_count) || (whole_log.frames_crc != piece_log.frames_crc) ||
        (whole.crc_errors != pieces.crc_errors) || (whole.bad_headers != pieces.bad_headers) ||
        (whole.used != pieces.used)) {
        abort();
    }
    return 0;
}
