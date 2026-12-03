#ifndef HAOLINK_FRAME_H
#define HAOLINK_FRAME_H

/* HaoLink frame layer (Part 1): CRC-32, little-endian field helpers, frame building and the receiver.
   C99, no malloc, no HAL, no OS. */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define HAO_LINK_MAGIC_FIRST 0xA5U
#define HAO_LINK_MAGIC_SECOND 0x5AU
#define HAO_LINK_PROTOCOL_VERSION 1U
#define HAO_LINK_HEADER_SIZE 16U
#define HAO_LINK_CRC_SIZE 4U
#define HAO_LINK_FRAME_OVERHEAD (HAO_LINK_HEADER_SIZE + HAO_LINK_CRC_SIZE)
#define HAO_LINK_MIN_MAX_PAYLOAD 128U

/* Flags (Part 1 §4) */
#define HAO_LINK_FLAGS_KIND_MASK 0x03U
#define HAO_LINK_KIND_REQUEST 0U
#define HAO_LINK_KIND_RESPONSE 1U
#define HAO_LINK_KIND_EVENT 2U
#define HAO_LINK_KIND_NOT_USED 3U
#define HAO_LINK_FLAG_NO_REPLY 0x04U
#define HAO_LINK_FLAGS_RESERVED_MASK 0xF8U /* bits 3-7; bit 3 is kept for signing (Annex B) */

/* Addresses (Part 1 §5) */
#define HAO_LINK_ADDRESS_HOST 0x00U
#define HAO_LINK_ADDRESS_DEVICE_FIRST 0x01U
#define HAO_LINK_ADDRESS_DEVICE_LAST 0xDFU
#define HAO_LINK_ADDRESS_EXTRA_HOST_FIRST 0xE0U
#define HAO_LINK_ADDRESS_EXTRA_HOST_LAST 0xFEU
#define HAO_LINK_ADDRESS_BROADCAST 0xFFU

/* Header offsets (Part 1 §3) */
#define HAO_LINK_OFFSET_VERSION 2U
#define HAO_LINK_OFFSET_FLAGS 3U
#define HAO_LINK_OFFSET_LENGTH 4U
#define HAO_LINK_OFFSET_MSG_ID 6U
#define HAO_LINK_OFFSET_TXN 8U
#define HAO_LINK_OFFSET_DST 10U
#define HAO_LINK_OFFSET_SRC 11U
#define HAO_LINK_OFFSET_STATUS 12U
#define HAO_LINK_OFFSET_RESERVED 13U
#define HAO_LINK_RESERVED_SIZE 3U

typedef struct {
    uint8_t version;
    uint8_t flags;
    uint16_t length; /* payload size N */
    uint16_t msg_id;
    uint16_t txn;
    uint8_t dst;
    uint8_t src;
    uint8_t status;
    uint8_t reserved[HAO_LINK_RESERVED_SIZE];
} hao_link_header_t;

/* CRC-32/ISO-HDLC, chained like zlib: start with 0, pass the last result to continue.
   HaoLink_Crc32(0, "123456789", 9) == 0xCBF43926. */
uint32_t HaoLink_Crc32(uint32_t crc, const uint8_t *data, size_t len);

/* Little-endian field helpers (Part 0 §3). */
void HaoLink_PutU16(uint8_t *at, uint16_t value);
void HaoLink_PutU32(uint8_t *at, uint32_t value);
void HaoLink_PutU64(uint8_t *at, uint64_t value);
uint16_t HaoLink_GetU16(const uint8_t *at);
uint32_t HaoLink_GetU32(const uint8_t *at);
uint64_t HaoLink_GetU64(const uint8_t *at);

/* true for 0x00 and 0xE0-0xFE (Part 1 §5). */
bool HaoLink_IsHostAddress(uint8_t address);

/* Writes magic, header (length = payload_len), payload and CRC into out.
   Returns the frame size, or 0 when out_size is too small or payload_len > 65535. */
size_t HaoLink_FrameBuild(const hao_link_header_t *header, const uint8_t *payload, size_t payload_len,
                          uint8_t *out, size_t out_size);

/* Reads the 16 header bytes of a frame (magic not checked). */
void HaoLink_HeaderRead(const uint8_t *frame, hao_link_header_t *header);

/* ── Receiver (Part 1 §8) ── */

/* Called once for every whole frame with a correct CRC. The bytes are only valid during the call. */
typedef void (*hao_link_frame_handler_t)(void *context, const uint8_t *frame, size_t frame_len);

typedef struct {
    uint8_t *buffer;
    size_t buffer_size;
    size_t used; /* bytes held; buffer[0] is A5 when used > 0 */
    uint16_t max_payload;
    uint32_t byte_timeout_ms;
    uint32_t last_byte_ms;
    uint32_t crc_errors;  /* frames dropped for a wrong CRC */
    uint32_t bad_headers; /* headers that failed the §8.2 rule 2 checks */
    uint32_t timeouts;    /* started frames dropped after the byte timeout */
} hao_link_receiver_t;

/* buffer_size MUST be at least max_payload + 20. Returns false when it is not, or max_payload < 128. */
bool HaoLink_ReceiverInit(hao_link_receiver_t *receiver, uint8_t *buffer, size_t buffer_size,
                          uint16_t max_payload, uint32_t byte_timeout_ms);

/* Drops any partial frame; counters are kept. */
void HaoLink_ReceiverReset(hao_link_receiver_t *receiver);

/* Feeds bytes that arrived at now_ms. Calls handler for each whole frame, in order. */
void HaoLink_ReceiverFeed(hao_link_receiver_t *receiver, const uint8_t *data, size_t len, uint32_t now_ms,
                          hao_link_frame_handler_t handler, void *context);

/* Drops a started frame that got no new byte for the byte timeout (§8.2 rule 5). */
void HaoLink_ReceiverTick(hao_link_receiver_t *receiver, uint32_t now_ms);

#endif /* HAOLINK_FRAME_H */
