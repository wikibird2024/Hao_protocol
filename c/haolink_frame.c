#include "haolink_frame.h"

#include <string.h>

#define CRC_FINAL_XOR 0xFFFFFFFFUL
#define NIBBLE_MASK 0x0FU
#define NIBBLE_BITS 4U
#define BYTE_BITS 8U
#define MAX_LENGTH_FIELD 65535U

/* CRC-32 of each 4-bit value, reflected polynomial 0xEDB88320. 64 bytes instead of a 1 KB table. */
static const uint32_t s_crc_nibble_table[16] = {
    0x00000000UL, 0x1DB71064UL, 0x3B6E20C8UL, 0x26D930ACUL, 0x76DC4190UL, 0x6B6B51F4UL, 0x4DB26158UL, 0x5005713CUL,
    0xEDB88320UL, 0xF00F9344UL, 0xD6D6A3E8UL, 0xCB61B38CUL, 0x9B64C2B0UL, 0x86D3D2D4UL, 0xA00AE278UL, 0xBDBDF21CUL,
};

uint32_t HaoLink_Crc32(uint32_t crc, const uint8_t *data, size_t len)
{
    size_t i;
    uint32_t value = crc ^ CRC_FINAL_XOR;

    for (i = 0U; i < len; i++) {
        value ^= (uint32_t)data[i];
        value = (value >> NIBBLE_BITS) ^ s_crc_nibble_table[value & NIBBLE_MASK];
        value = (value >> NIBBLE_BITS) ^ s_crc_nibble_table[value & NIBBLE_MASK];
    }
    return value ^ CRC_FINAL_XOR;
}

void HaoLink_PutU16(uint8_t *at, uint16_t value)
{
    at[0] = (uint8_t)(value & 0xFFU);
    at[1] = (uint8_t)(value >> BYTE_BITS);
}

void HaoLink_PutU32(uint8_t *at, uint32_t value)
{
    size_t i;

    for (i = 0U; i < 4U; i++) {
        at[i] = (uint8_t)((value >> (BYTE_BITS * i)) & 0xFFU);
    }
}

void HaoLink_PutU64(uint8_t *at, uint64_t value)
{
    size_t i;

    for (i = 0U; i < 8U; i++) {
        at[i] = (uint8_t)((value >> (BYTE_BITS * i)) & 0xFFU);
    }
}

uint16_t HaoLink_GetU16(const uint8_t *at)
{
    return (uint16_t)((uint16_t)at[0] | (uint16_t)((uint16_t)at[1] << BYTE_BITS));
}

uint32_t HaoLink_GetU32(const uint8_t *at)
{
    size_t i;
    uint32_t value = 0U;

    for (i = 0U; i < 4U; i++) {
        value |= (uint32_t)at[i] << (BYTE_BITS * i);
    }
    return value;
}

uint64_t HaoLink_GetU64(const uint8_t *at)
{
    size_t i;
    uint64_t value = 0U;

    for (i = 0U; i < 8U; i++) {
        value |= (uint64_t)at[i] << (BYTE_BITS * i);
    }
    return value;
}

bool HaoLink_IsHostAddress(uint8_t address)
{
    return (address == HAO_LINK_ADDRESS_HOST) ||
           ((address >= HAO_LINK_ADDRESS_EXTRA_HOST_FIRST) && (address <= HAO_LINK_ADDRESS_EXTRA_HOST_LAST));
}

size_t HaoLink_FrameBuild(const hao_link_header_t *header, const uint8_t *payload, size_t payload_len,
                          uint8_t *out, size_t out_size)
{
    size_t frame_len = payload_len + HAO_LINK_FRAME_OVERHEAD;
    uint32_t crc;

    if ((payload_len > MAX_LENGTH_FIELD) || (out_size < frame_len)) {
        return 0U;
    }
    out[0] = HAO_LINK_MAGIC_FIRST;
    out[1] = HAO_LINK_MAGIC_SECOND;
    out[HAO_LINK_OFFSET_VERSION] = header->version;
    out[HAO_LINK_OFFSET_FLAGS] = header->flags;
    HaoLink_PutU16(&out[HAO_LINK_OFFSET_LENGTH], (uint16_t)payload_len);
    HaoLink_PutU16(&out[HAO_LINK_OFFSET_MSG_ID], header->msg_id);
    HaoLink_PutU16(&out[HAO_LINK_OFFSET_TXN], header->txn);
    out[HAO_LINK_OFFSET_DST] = header->dst;
    out[HAO_LINK_OFFSET_SRC] = header->src;
    out[HAO_LINK_OFFSET_STATUS] = header->status;
    memcpy(&out[HAO_LINK_OFFSET_RESERVED], header->reserved, HAO_LINK_RESERVED_SIZE);
    if (payload_len > 0U) {
        memmove(&out[HAO_LINK_HEADER_SIZE], payload, payload_len);
    }
    crc = HaoLink_Crc32(0U, &out[HAO_LINK_OFFSET_VERSION], HAO_LINK_HEADER_SIZE - 2U + payload_len);
    HaoLink_PutU32(&out[HAO_LINK_HEADER_SIZE + payload_len], crc);
    return frame_len;
}

void HaoLink_HeaderRead(const uint8_t *frame, hao_link_header_t *header)
{
    header->version = frame[HAO_LINK_OFFSET_VERSION];
    header->flags = frame[HAO_LINK_OFFSET_FLAGS];
    header->length = HaoLink_GetU16(&frame[HAO_LINK_OFFSET_LENGTH]);
    header->msg_id = HaoLink_GetU16(&frame[HAO_LINK_OFFSET_MSG_ID]);
    header->txn = HaoLink_GetU16(&frame[HAO_LINK_OFFSET_TXN]);
    header->dst = frame[HAO_LINK_OFFSET_DST];
    header->src = frame[HAO_LINK_OFFSET_SRC];
    header->status = frame[HAO_LINK_OFFSET_STATUS];
    memcpy(header->reserved, &frame[HAO_LINK_OFFSET_RESERVED], HAO_LINK_RESERVED_SIZE);
}

/* ── Receiver ── */

/* Drops buffer[0 .. from) and every byte up to the next possible start of a frame: "A5 5A", or a lone A5
   as the last byte. Used to rescan after a failed check (from = 1) or after a whole frame (from = its size). */
static void resync(hao_link_receiver_t *receiver, size_t from)
{
    size_t start = from;
    uint8_t *buffer = receiver->buffer;

    while (start < receiver->used) {
        if ((buffer[start] == HAO_LINK_MAGIC_FIRST) &&
            (((start + 1U) == receiver->used) || (buffer[start + 1U] == HAO_LINK_MAGIC_SECOND))) {
            break;
        }
        start++;
    }
    receiver->used -= start;
    if (receiver->used > 0U) {
        memmove(buffer, &buffer[start], receiver->used);
    }
}

static bool is_header_valid(const hao_link_receiver_t *receiver)
{
    const uint8_t *buffer = receiver->buffer;
    uint16_t length = HaoLink_GetU16(&buffer[HAO_LINK_OFFSET_LENGTH]);

    return (buffer[HAO_LINK_OFFSET_VERSION] == HAO_LINK_PROTOCOL_VERSION) &&
           ((buffer[HAO_LINK_OFFSET_FLAGS] & HAO_LINK_FLAGS_KIND_MASK) != HAO_LINK_KIND_NOT_USED) &&
           (length <= receiver->max_payload);
}

/* Checks what the buffer holds now; a rescan can bring a whole header or frame to the front at once. */
static void check_buffer(hao_link_receiver_t *receiver, hao_link_frame_handler_t handler, void *context)
{
    for (;;) {
        size_t frame_len;
        uint32_t crc_received;
        uint32_t crc_computed;

        if (receiver->used < HAO_LINK_HEADER_SIZE) {
            return;
        }
        if (!is_header_valid(receiver)) {
            receiver->bad_headers++;
            resync(receiver, 1U);
            continue;
        }
        frame_len = (size_t)HaoLink_GetU16(&receiver->buffer[HAO_LINK_OFFSET_LENGTH]) + HAO_LINK_FRAME_OVERHEAD;
        if (receiver->used < frame_len) {
            return;
        }
        crc_received = HaoLink_GetU32(&receiver->buffer[frame_len - HAO_LINK_CRC_SIZE]);
        crc_computed = HaoLink_Crc32(0U, &receiver->buffer[HAO_LINK_OFFSET_VERSION],
                                     frame_len - HAO_LINK_CRC_SIZE - HAO_LINK_OFFSET_VERSION);
        if (crc_received != crc_computed) {
            receiver->crc_errors++;
            resync(receiver, 1U);
            continue;
        }
        if (handler != NULL) {
            handler(context, receiver->buffer, frame_len);
        }
        resync(receiver, frame_len);
    }
}

bool HaoLink_ReceiverInit(hao_link_receiver_t *receiver, uint8_t *buffer, size_t buffer_size,
                          uint16_t max_payload, uint32_t byte_timeout_ms)
{
    memset(receiver, 0, sizeof(*receiver));
    if ((buffer == NULL) || (max_payload < HAO_LINK_MIN_MAX_PAYLOAD) ||
        (buffer_size < ((size_t)max_payload + HAO_LINK_FRAME_OVERHEAD))) {
        return false;
    }
    receiver->buffer = buffer;
    receiver->buffer_size = buffer_size;
    receiver->max_payload = max_payload;
    receiver->byte_timeout_ms = byte_timeout_ms;
    return true;
}

void HaoLink_ReceiverReset(hao_link_receiver_t *receiver)
{
    receiver->used = 0U;
}

void HaoLink_ReceiverTick(hao_link_receiver_t *receiver, uint32_t now_ms)
{
    if ((receiver->used > 0U) && ((uint32_t)(now_ms - receiver->last_byte_ms) >= receiver->byte_timeout_ms)) {
        if (receiver->used >= 2U) {
            receiver->timeouts++; /* a lone A5 is junk, not a started frame */
        }
        receiver->used = 0U;
    }
}

void HaoLink_ReceiverFeed(hao_link_receiver_t *receiver, const uint8_t *data, size_t len, uint32_t now_ms,
                          hao_link_frame_handler_t handler, void *context)
{
    size_t i;

    if (receiver->buffer == NULL) {
        return;
    }
    HaoLink_ReceiverTick(receiver, now_ms);
    for (i = 0U; i < len; i++) {
        if ((receiver->used == 0U) && (data[i] != HAO_LINK_MAGIC_FIRST)) {
            continue;
        }
        /* used stays below max_payload + 20: check_buffer runs after every byte and ends a frame at its size. */
        receiver->buffer[receiver->used] = data[i];
        receiver->used++;
        if (receiver->used == 2U) {
            resync(receiver, 0U);
        }
        check_buffer(receiver, handler, context);
    }
    if (len > 0U) {
        receiver->last_byte_ms = now_ms;
    }
}
