/* libFuzzer target: the whole device library driven by a script of operations read from the input:
   raw bytes, well-formed requests, clock steps, events, job ends, links opened and closed.
   Checks, beyond the sanitizers:
   - every frame the device sends is a valid response or event from its own address;
   - a response goes to a host address, on the link the request came in on;
   - StopAll addressed to this device (or broadcast) always calls stop_all (Part 2 §5.6);
   - on a shared bus, an event goes out only right after this device's own response (Part 1 §11). */

#include "haolink_device.h"

#include <stdlib.h>
#include <string.h>

#define DEVICE_ADDRESS 0x01U
#define LINK_COUNT 3U
#define MSG_JOB 0x1000U    /* repeat-safe long job */
#define MSG_UNSAFE 0x1001U /* repeat-unsafe, echoes its payload */
#define REQUEST_PAYLOAD_MAX 40U
#define RAW_BYTES_MAX 64U
#define EVENT_PAYLOAD_MAX 48U
#define TICK_STEP_MS 7U

typedef struct {
    const uint8_t *data;
    size_t size;
    size_t at;
} script_t;

typedef enum {
    OP_RAW_BYTES = 0,
    OP_REQUEST,
    OP_TICK,
    OP_EVENT,
    OP_FINISH_JOB,
    OP_LINK,
    OP_COUNT
} operation_t;

int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size);

static hao_link_device_t s_device;
static uint32_t s_stop_all_count;
static hao_link_job_t s_job;
static bool s_has_job;
static int s_request_link; /* link of the request being handled; -1 outside a request */
static bool s_has_bus_turn[LINK_COUNT];

static const hao_link_message_info_t s_project_messages[] = {
    {MSG_JOB, false, false, true, 0U},
    {MSG_UNSAFE, false, true, false, 0U},
};

static uint8_t next_byte(script_t *script)
{
    uint8_t value = 0U;

    if (script->at < script->size) {
        value = script->data[script->at];
        script->at++;
    }
    return value;
}

static bool check_sent(void *context, uint8_t link_id, const uint8_t *frame, size_t frame_len)
{
    hao_link_header_t header;
    uint8_t kind;

    (void)context;
    if ((link_id >= LINK_COUNT) || (frame_len < HAO_LINK_FRAME_OVERHEAD)) {
        abort();
    }
    HaoLink_HeaderRead(frame, &header);
    kind = (uint8_t)(header.flags & HAO_LINK_FLAGS_KIND_MASK);
    if ((frame[0] != HAO_LINK_MAGIC_FIRST) || (frame[1] != HAO_LINK_MAGIC_SECOND) ||
        ((size_t)header.length + HAO_LINK_FRAME_OVERHEAD != frame_len) || (header.length > HAO_LINK_MAX_PAYLOAD) ||
        (HaoLink_Crc32(0U, &frame[HAO_LINK_OFFSET_VERSION], frame_len - HAO_LINK_CRC_SIZE - HAO_LINK_OFFSET_VERSION) !=
         HaoLink_GetU32(&frame[frame_len - HAO_LINK_CRC_SIZE])) ||
        (header.src != DEVICE_ADDRESS) || (header.flags & HAO_LINK_FLAGS_RESERVED_MASK) != 0U) {
        abort();
    }
    if (kind == HAO_LINK_KIND_RESPONSE) {
        if (!HaoLink_IsHostAddress(header.dst) || (s_request_link != (int)link_id)) {
            abort();
        }
        s_has_bus_turn[link_id] = true;
    } else if (kind == HAO_LINK_KIND_EVENT) {
        if ((header.dst != HAO_LINK_ADDRESS_HOST) || (header.status != 0U)) {
            abort();
        }
        if (s_device.links[link_id].is_shared_bus && !s_has_bus_turn[link_id]) {
            abort();
        }
    } else {
        abort();
    }
    return true;
}

static void count_stop_all(void *context)
{
    (void)context;
    s_stop_all_count++;
}

static uint8_t handle_request(void *context, const hao_link_request_t *request, hao_link_reply_t *reply)
{
    (void)context;
    if (request->msg_id == MSG_JOB) {
        if (request->is_job_running) {
            return HAO_LINK_STATUS_BUSY;
        }
        s_job = request->job;
        s_has_job = true;
        return HAO_LINK_STATUS_ACCEPTED;
    }
    if (request->msg_id == MSG_UNSAFE) {
        uint16_t len = (request->payload_len < reply->payload_size) ? request->payload_len : reply->payload_size;

        if (len > 0U) {
            memcpy(reply->payload, request->payload, len);
        }
        reply->payload_len = len;
        return HAO_LINK_STATUS_OK;
    }
    return HAO_LINK_STATUS_UNKNOWN_MSG;
}

static void receive(uint8_t link_id, const uint8_t *bytes, size_t len, uint32_t now_ms)
{
    size_t i;

    s_request_link = (int)link_id;
    for (i = 0U; i < LINK_COUNT; i++) {
        s_has_bus_turn[i] = false;
    }
    HaoLink_DeviceReceive(&s_device, link_id, bytes, len, now_ms);
    s_request_link = -1;
    for (i = 0U; i < LINK_COUNT; i++) {
        s_has_bus_turn[i] = false; /* the turn ends with the request */
    }
}

static void send_request(script_t *script, uint32_t now_ms)
{
    static const uint16_t msg_ids[] = {HAO_LINK_MSG_PING,      HAO_LINK_MSG_GET_INFO, HAO_LINK_MSG_HEARTBEAT,
                                       HAO_LINK_MSG_GET_STATS, HAO_LINK_MSG_STOP_ALL, HAO_LINK_MSG_RESET,
                                       HAO_LINK_MSG_LOG,       MSG_JOB,               MSG_UNSAFE};
    static const uint8_t sources[] = {HAO_LINK_ADDRESS_HOST, 0xE1U, 0xFEU, 0x05U, HAO_LINK_ADDRESS_BROADCAST};
    static const uint8_t destinations[] = {DEVICE_ADDRESS, HAO_LINK_ADDRESS_BROADCAST, 0x02U};
    uint8_t payload[REQUEST_PAYLOAD_MAX];
    uint8_t frame[REQUEST_PAYLOAD_MAX + HAO_LINK_FRAME_OVERHEAD];
    hao_link_header_t header;
    uint8_t link_id = (uint8_t)(next_byte(script) % LINK_COUNT);
    uint8_t choice = next_byte(script);
    size_t payload_len = (size_t)(next_byte(script) % REQUEST_PAYLOAD_MAX);
    uint32_t stop_all_before = s_stop_all_count;
    size_t frame_len;
    size_t i;

    memset(&header, 0, sizeof(header));
    header.version = HAO_LINK_PROTOCOL_VERSION;
    header.flags = next_byte(script);
    header.msg_id = msg_ids[choice % (sizeof(msg_ids) / sizeof(msg_ids[0]))];
    header.txn = (uint16_t)(next_byte(script) % 4U); /* few txn values, so retries and the cache are hit */
    header.src = sources[(choice / 16U) % sizeof(sources)];
    header.dst = destinations[(choice / 128U) + (next_byte(script) % 2U)];
    if ((next_byte(script) % 16U) == 0U) {
        header.reserved[1] = 1U;
    }
    for (i = 0U; i < payload_len; i++) {
        payload[i] = next_byte(script);
    }
    frame_len = HaoLink_FrameBuild(&header, payload, payload_len, frame, sizeof(frame));
    if (frame_len == 0U) {
        abort();
    }
    if (s_device.links[link_id].is_open && ((header.flags & HAO_LINK_FLAGS_KIND_MASK) == HAO_LINK_KIND_REQUEST)) {
        /* drop what an earlier raw-bytes step left half-received, so this frame is read as sent */
        HaoLink_ReceiverReset(&s_device.links[link_id].receiver);
    }
    receive(link_id, frame, frame_len, now_ms);
    if (s_device.links[link_id].is_open && (header.msg_id == HAO_LINK_MSG_STOP_ALL) &&
        ((header.flags & HAO_LINK_FLAGS_KIND_MASK) == HAO_LINK_KIND_REQUEST) && (header.dst != 0x02U) &&
        (s_stop_all_count == stop_all_before)) {
        abort(); /* StopAll was refused */
    }
}

int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size)
{
    script_t script = {data, size, 0U};
    hao_link_device_config_t config;
    uint32_t now_ms = 0U;
    uint8_t bytes[EVENT_PAYLOAD_MAX > RAW_BYTES_MAX ? EVENT_PAYLOAD_MAX : RAW_BYTES_MAX];
    uint8_t link_id;

    memset(&config, 0, sizeof(config));
    config.address = DEVICE_ADDRESS;
    config.name = "fuzz";
    config.project_messages = s_project_messages;
    config.project_message_count = sizeof(s_project_messages) / sizeof(s_project_messages[0]);
    config.send = check_sent;
    config.stop_all = count_stop_all;
    config.handle_request = handle_request;
    s_stop_all_count = 0U;
    s_has_job = false;
    s_request_link = -1;
    if (!HaoLink_DeviceInit(&s_device, &config)) {
        abort();
    }
    (void)HaoLink_DeviceOpenLink(&s_device, 0U, HAO_LINK_LINK_WIRED);
    (void)HaoLink_DeviceOpenLink(&s_device, 1U, HAO_LINK_LINK_NETWORK);
    (void)HaoLink_DeviceOpenLink(&s_device, 2U, HAO_LINK_LINK_SHARED_BUS);

    while (script.at < script.size) {
        operation_t operation = (operation_t)(next_byte(&script) % (uint8_t)OP_COUNT);
        size_t len;
        size_t i;

        switch (operation) {
        case OP_RAW_BYTES:
            link_id = (uint8_t)(next_byte(&script) % LINK_COUNT);
            len = (size_t)(next_byte(&script) % RAW_BYTES_MAX);
            for (i = 0U; i < len; i++) {
                bytes[i] = next_byte(&script);
            }
            receive(link_id, bytes, len, now_ms);
            break;
        case OP_REQUEST:
            send_request(&script, now_ms);
            break;
        case OP_TICK:
            now_ms += (uint32_t)next_byte(&script) * TICK_STEP_MS;
            HaoLink_DeviceTick(&s_device, now_ms);
            break;
        case OP_EVENT:
            len = (size_t)(next_byte(&script) % EVENT_PAYLOAD_MAX);
            memset(bytes, 0x42, len);
            (void)HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_LOG, bytes, len);
            break;
        case OP_FINISH_JOB:
            if (s_has_job) {
                len = (size_t)(next_byte(&script) % (HAO_LINK_JOB_RESULT_MAX + 8U));
                memset(bytes, 0x24, len);
                (void)HaoLink_DeviceFinishJob(&s_device, &s_job, next_byte(&script), bytes, len);
            }
            break;
        case OP_LINK:
            link_id = (uint8_t)(next_byte(&script) % LINK_COUNT);
            if (s_device.links[link_id].is_open) {
                HaoLink_DeviceCloseLink(&s_device, link_id);
            } else {
                (void)HaoLink_DeviceOpenLink(&s_device, link_id,
                                             (hao_link_link_class_t)(next_byte(&script) % 3U));
            }
            break;
        default:
            abort();
        }
    }
    return 0;
}
