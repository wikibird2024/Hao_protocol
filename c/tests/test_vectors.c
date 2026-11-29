#include "test_check.h"
#include "haolink_frame.h"
#include "vectors_data.h"

#include <string.h>

#define ARRAY_COUNT(array) (sizeof(array) / sizeof((array)[0]))
#define MAX_TEST_FRAME 1024U
#define MAX_CAPTURED 8U
#define BLE_PIECE_SIZE 20U /* ATT_MTU 23 - 3: the smallest BLE write (Part 1 §11.3 rule 4) */

typedef struct {
    size_t count;
    size_t len[MAX_CAPTURED];
    uint8_t bytes[MAX_CAPTURED][MAX_TEST_FRAME];
} captured_frames_t;

static void capture_frame(void *context, const uint8_t *frame, size_t frame_len)
{
    captured_frames_t *captured = (captured_frames_t *)context;

    if ((captured->count < MAX_CAPTURED) && (frame_len <= MAX_TEST_FRAME)) {
        memcpy(captured->bytes[captured->count], frame, frame_len);
        captured->len[captured->count] = frame_len;
    }
    captured->count++;
}

static void test_crc(void)
{
    size_t i;

    Test_Section("crc vectors");
    for (i = 0U; i < ARRAY_COUNT(s_crc_vectors); i++) {
        const crc_vector_t *vector = &s_crc_vectors[i];
        size_t half = vector->input_len / 2U;
        uint32_t chained = HaoLink_Crc32(HaoLink_Crc32(0U, vector->input, half), &vector->input[half],
                                         vector->input_len - half);

        CHECK(HaoLink_Crc32(0U, vector->input, vector->input_len) == vector->crc);
        CHECK(chained == vector->crc);
    }
}

static void test_frames(void)
{
    size_t i;
    uint8_t out[MAX_TEST_FRAME];

    Test_Section("frame vectors");
    for (i = 0U; i < ARRAY_COUNT(s_frame_vectors); i++) {
        const frame_vector_t *vector = &s_frame_vectors[i];
        hao_link_header_t header;
        hao_link_header_t read_back;
        size_t frame_len;

        memset(&header, 0, sizeof(header));
        header.version = vector->version;
        header.flags = vector->flags;
        header.msg_id = vector->msg_id;
        header.txn = vector->txn;
        header.dst = vector->dst;
        header.src = vector->src;
        header.status = vector->status;
        frame_len = HaoLink_FrameBuild(&header, vector->payload, vector->payload_len, out, sizeof(out));
        CHECK(frame_len == vector->frame_len);
        CHECK(memcmp(out, vector->frame, vector->frame_len) == 0);

        HaoLink_HeaderRead(vector->frame, &read_back);
        CHECK(read_back.version == vector->version);
        CHECK(read_back.flags == vector->flags);
        CHECK(read_back.length == vector->payload_len);
        CHECK(read_back.msg_id == vector->msg_id);
        CHECK(read_back.txn == vector->txn);
        CHECK(read_back.dst == vector->dst);
        CHECK(read_back.src == vector->src);
        CHECK(read_back.status == vector->status);
        CHECK(HaoLink_FrameBuild(&header, vector->payload, vector->payload_len, out, vector->frame_len - 1U) == 0U);
    }
}

/* Feeds the stream in pieces of piece_size bytes (0 = all at once) and compares with the vector. */
static void check_stream(const stream_vector_t *vector, size_t piece_size)
{
    static uint8_t buffer[MAX_TEST_FRAME];
    static captured_frames_t captured;
    hao_link_receiver_t receiver;
    size_t offset = 0U;
    size_t i;

    memset(&captured, 0, sizeof(captured));
    CHECK(HaoLink_ReceiverInit(&receiver, buffer, sizeof(buffer), vector->max_payload, 100U));
    while (offset < vector->input_len) {
        size_t piece = (piece_size == 0U) ? vector->input_len : piece_size;

        if (piece > (vector->input_len - offset)) {
            piece = vector->input_len - offset;
        }
        HaoLink_ReceiverFeed(&receiver, &vector->input[offset], piece, 0U, capture_frame, &captured);
        offset += piece;
    }
    CHECK(captured.count == vector->frame_count);
    for (i = 0U; (i < vector->frame_count) && (i < captured.count) && (i < MAX_CAPTURED); i++) {
        CHECK(captured.len[i] == vector->frames[i].len);
        CHECK(memcmp(captured.bytes[i], vector->frames[i].bytes, vector->frames[i].len) == 0);
    }
    CHECK(receiver.crc_errors == vector->crc_errors);
    CHECK(receiver.bad_headers == vector->bad_headers);
}

static void test_streams(void)
{
    size_t i;

    Test_Section("stream vectors");
    for (i = 0U; i < ARRAY_COUNT(s_stream_vectors); i++) {
        check_stream(&s_stream_vectors[i], 0U);
        check_stream(&s_stream_vectors[i], 1U);
        check_stream(&s_stream_vectors[i], BLE_PIECE_SIZE);
    }
}

static size_t put_scalar(uint8_t *at, uint8_t size, uint64_t number)
{
    switch (size) {
    case 1U:
        at[0] = (uint8_t)number;
        break;
    case 2U:
        HaoLink_PutU16(at, (uint16_t)number);
        break;
    case 4U:
        HaoLink_PutU32(at, (uint32_t)number);
        break;
    default:
        HaoLink_PutU64(at, number);
        break;
    }
    return size;
}

static void test_payloads(void)
{
    size_t i;
    uint8_t out[MAX_TEST_FRAME];

    Test_Section("payload vectors");
    for (i = 0U; i < ARRAY_COUNT(s_payload_vectors); i++) {
        const payload_vector_t *vector = &s_payload_vectors[i];
        size_t len = 0U;
        size_t number;

        for (number = 0U; number < vector->field_count; number++) {
            const payload_field_t *field = &s_payload_fields[vector->first_field + number];
            size_t item;

            if (strcmp(field->kind, "scalar") == 0) {
                len += put_scalar(&out[len], field->size, field->number);
                CHECK((field->size != 2U) || (HaoLink_GetU16(&out[len - 2U]) == (uint16_t)field->number));
                CHECK((field->size != 4U) || (HaoLink_GetU32(&out[len - 4U]) == (uint32_t)field->number));
                CHECK((field->size != 8U) || (HaoLink_GetU64(&out[len - 8U]) == field->number));
            } else if (strcmp(field->kind, "array") == 0) {
                for (item = 0U; item < field->item_count; item++) {
                    len += put_scalar(&out[len], field->size, field->items[item]);
                }
            } else if (strcmp(field->kind, "str") == 0) {
                out[len] = (uint8_t)field->bytes_len;
                len++;
                memcpy(&out[len], field->bytes, field->bytes_len);
                len += field->bytes_len;
            } else {
                memcpy(&out[len], field->bytes, field->bytes_len);
                len += field->bytes_len;
            }
        }
        CHECK(len == vector->payload_len);
        CHECK(memcmp(out, vector->payload, vector->payload_len) == 0);
    }
}

static void test_receiver_timeout(void)
{
    static uint8_t buffer[MAX_TEST_FRAME];
    static captured_frames_t captured;
    hao_link_receiver_t receiver;
    const frame_vector_t *ping = &s_frame_vectors[0];

    Test_Section("receiver byte timeout");
    memset(&captured, 0, sizeof(captured));
    CHECK(HaoLink_ReceiverInit(&receiver, buffer, sizeof(buffer), 128U, 100U));
    CHECK(!HaoLink_ReceiverInit(&receiver, buffer, 147U, 128U, 100U)); /* needs 128 + 20 bytes */
    CHECK(HaoLink_ReceiverInit(&receiver, buffer, sizeof(buffer), 128U, 100U));
    HaoLink_ReceiverFeed(&receiver, ping->frame, 10U, 1000U, capture_frame, &captured);
    HaoLink_ReceiverTick(&receiver, 1099U);
    CHECK(receiver.used == 10U);
    HaoLink_ReceiverTick(&receiver, 1100U);
    CHECK(receiver.used == 0U);
    CHECK(receiver.timeouts == 1U);
    /* The rest of the old frame arrives late: it is junk, and the next whole frame is still found. */
    HaoLink_ReceiverFeed(&receiver, &ping->frame[10], ping->frame_len - 10U, 1200U, capture_frame, &captured);
    HaoLink_ReceiverFeed(&receiver, ping->frame, ping->frame_len, 1201U, capture_frame, &captured);
    CHECK(captured.count == 1U);
    /* A gap longer than the timeout between two Feed calls drops the started frame. */
    HaoLink_ReceiverFeed(&receiver, ping->frame, 5U, 2000U, capture_frame, &captured);
    HaoLink_ReceiverFeed(&receiver, &ping->frame[5], ping->frame_len - 5U, 2500U, capture_frame, &captured);
    CHECK(captured.count == 1U);
    CHECK(receiver.timeouts == 2U);
}

void TestVectors_Run(void)
{
    test_crc();
    test_frames();
    test_streams();
    test_payloads();
    test_receiver_timeout();
}
