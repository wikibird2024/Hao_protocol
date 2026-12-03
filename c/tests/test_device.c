#include "test_check.h"
#include "haolink_device.h"

#include <string.h>

#define MAX_SENT 64U
#define DEVICE_ADDRESS 0x01U
#define SECOND_HOST 0xE1U
#define LINK_USB 0U
#define LINK_BLE 1U
#define LINK_RS485 2U
#define MSG_MOVE 0x1000U  /* test project message: a long job, repeat-safe */
#define MSG_MOVE_BY 0x1001U /* test project message: repeat-unsafe, broadcast OK */
#define WATCHDOG_MS 300U

typedef struct {
    uint8_t link_id;
    hao_link_header_t header;
    uint8_t payload[HAO_LINK_MAX_PAYLOAD];
} sent_frame_t;

static sent_frame_t s_sent[MAX_SENT];
static size_t s_sent_count;
static uint32_t s_stop_all_count;
static uint32_t s_upgrade_begin_count;
static uint32_t s_move_by_count;
static bool s_is_link_failing[HAO_LINK_MAX_LINKS];
static hao_link_job_t s_last_job;
static hao_link_request_t s_last_request;
static hao_link_device_t s_device;

static const hao_link_message_info_t s_project_messages[] = {
    {MSG_MOVE, false, false, true, 4U},
    {MSG_MOVE_BY, false, true, false, 0U},
};

static bool fake_send(void *context, uint8_t link_id, const uint8_t *frame, size_t frame_len)
{
    sent_frame_t *sent;

    (void)context;
    if (s_is_link_failing[link_id] || (s_sent_count >= MAX_SENT)) {
        return false;
    }
    sent = &s_sent[s_sent_count];
    sent->link_id = link_id;
    HaoLink_HeaderRead(frame, &sent->header);
    memcpy(sent->payload, &frame[HAO_LINK_HEADER_SIZE], frame_len - HAO_LINK_FRAME_OVERHEAD);
    s_sent_count++;
    return true;
}

static void fake_stop_all(void *context)
{
    (void)context;
    s_stop_all_count++;
}

static uint8_t fake_handle_request(void *context, const hao_link_request_t *request, hao_link_reply_t *reply)
{
    (void)context;
    s_last_request = *request;
    switch (request->msg_id) {
    case HAO_LINK_MSG_UPGRADE_BEGIN:
        s_upgrade_begin_count++;
        HaoLink_PutU16(reply->payload, (uint16_t)s_upgrade_begin_count); /* shows which run answered */
        reply->payload_len = 2U;
        return HAO_LINK_STATUS_OK;
    case MSG_MOVE:
        if (request->is_job_running) {
            return HAO_LINK_STATUS_BUSY;
        }
        s_last_job = request->job;
        return HAO_LINK_STATUS_ACCEPTED;
    case MSG_MOVE_BY:
        s_move_by_count++;
        return HAO_LINK_STATUS_OK;
    default:
        return HAO_LINK_STATUS_UNKNOWN_MSG;
    }
}

static void start_device(void)
{
    hao_link_device_config_t config;

    memset(&config, 0, sizeof(config));
    config.address = DEVICE_ADDRESS;
    config.fw_major = 1U;
    config.fw_minor = 2U;
    config.fw_patch = 3U;
    config.device_type = 0x0102U;
    config.schema_crc = HAO_LINK_SCHEMA_CRC;
    config.uid[0] = 0xAAU;
    config.name = "test-board";
    config.project_messages = s_project_messages;
    config.project_message_count = sizeof(s_project_messages) / sizeof(s_project_messages[0]);
    config.send = fake_send;
    config.stop_all = fake_stop_all;
    config.handle_request = fake_handle_request;
    memset(s_sent, 0, sizeof(s_sent));
    memset(s_is_link_failing, 0, sizeof(s_is_link_failing));
    s_sent_count = 0U;
    s_stop_all_count = 0U;
    s_upgrade_begin_count = 0U;
    s_move_by_count = 0U;
    CHECK(HaoLink_DeviceInit(&s_device, &config));
    CHECK(HaoLink_DeviceOpenLink(&s_device, LINK_USB, HAO_LINK_LINK_WIRED));
    CHECK(HaoLink_DeviceOpenLink(&s_device, LINK_BLE, HAO_LINK_LINK_NETWORK));
}

/* Sends one request frame to the device; reserved_byte goes in header byte 13. */
static void send_full(uint8_t link_id, uint8_t src, uint8_t dst, uint8_t flags, uint16_t msg_id, uint16_t txn,
                      const uint8_t *payload, size_t payload_len, uint8_t reserved_byte, uint32_t now_ms)
{
    uint8_t frame[HAO_LINK_MAX_PAYLOAD + HAO_LINK_FRAME_OVERHEAD];
    hao_link_header_t header;
    size_t frame_len;

    memset(&header, 0, sizeof(header));
    header.version = HAO_LINK_PROTOCOL_VERSION;
    header.flags = flags;
    header.msg_id = msg_id;
    header.txn = txn;
    header.dst = dst;
    header.src = src;
    header.reserved[0] = reserved_byte;
    frame_len = HaoLink_FrameBuild(&header, payload, payload_len, frame, sizeof(frame));
    CHECK(frame_len > 0U);
    HaoLink_DeviceReceive(&s_device, link_id, frame, frame_len, now_ms);
}

static void send_request(uint8_t link_id, uint8_t src, uint16_t msg_id, uint16_t txn, const uint8_t *payload,
                         size_t payload_len, uint32_t now_ms)
{
    send_full(link_id, src, DEVICE_ADDRESS, HAO_LINK_KIND_REQUEST, msg_id, txn, payload, payload_len, 0U, now_ms);
}

static void send_heartbeat(uint8_t link_id, uint8_t src, uint16_t timeout_ms, uint16_t txn, uint32_t now_ms)
{
    uint8_t payload[2];

    HaoLink_PutU16(payload, timeout_ms);
    send_request(link_id, src, HAO_LINK_MSG_HEARTBEAT, txn, payload, sizeof(payload), now_ms);
}

static const sent_frame_t *last_sent(void)
{
    return (s_sent_count > 0U) ? &s_sent[s_sent_count - 1U] : NULL;
}

static bool is_last_response(uint8_t link_id, uint8_t dst, uint16_t msg_id, uint16_t txn, uint8_t status)
{
    const sent_frame_t *sent = last_sent();

    return (sent != NULL) && (sent->link_id == link_id) &&
           ((sent->header.flags & HAO_LINK_FLAGS_KIND_MASK) == HAO_LINK_KIND_RESPONSE) &&
           (sent->header.dst == dst) && (sent->header.src == DEVICE_ADDRESS) && (sent->header.msg_id == msg_id) &&
           (sent->header.txn == txn) && (sent->header.status == status);
}

static size_t count_events(uint16_t msg_id, size_t from)
{
    size_t i;
    size_t count = 0U;

    for (i = from; i < s_sent_count; i++) {
        if (((s_sent[i].header.flags & HAO_LINK_FLAGS_KIND_MASK) == HAO_LINK_KIND_EVENT) &&
            (s_sent[i].header.msg_id == msg_id)) {
            count++;
        }
    }
    return count;
}

static void test_basics(void)
{
    const uint8_t hello[] = {'h', 'i'};
    const sent_frame_t *sent;
    size_t before;

    Test_Section("device basics");
    start_device();
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, 7U, hello, sizeof(hello), 0U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, 7U, HAO_LINK_STATUS_OK));
    CHECK((last_sent()->header.length == 2U) && (memcmp(last_sent()->payload, hello, 2U) == 0));

    /* Second host on a shared link: the answer goes back to its own address, on the arrival link. */
    send_request(LINK_BLE, SECOND_HOST, HAO_LINK_MSG_GET_INFO, 8U, NULL, 0U, 0U);
    CHECK(is_last_response(LINK_BLE, SECOND_HOST, HAO_LINK_MSG_GET_INFO, 8U, HAO_LINK_STATUS_OK));
    sent = last_sent();
    CHECK(sent->header.length == HAO_LINK_GET_INFO_RSP_MIN_LEN + 10U);
    CHECK(sent->payload[HAO_LINK_GET_INFO_RSP_PROTO_VERSION_OFFSET] == 1U);
    CHECK(HaoLink_GetU16(&sent->payload[HAO_LINK_GET_INFO_RSP_MAX_PAYLOAD_OFFSET]) == HAO_LINK_MAX_PAYLOAD);
    CHECK(HaoLink_GetU32(&sent->payload[HAO_LINK_GET_INFO_RSP_SCHEMA_CRC_OFFSET]) == HAO_LINK_SCHEMA_CRC);
    CHECK(sent->payload[HAO_LINK_GET_INFO_RSP_UID_OFFSET] == 0xAAU);
    CHECK(sent->payload[HAO_LINK_GET_INFO_RSP_NAME_OFFSET] == 10U);
    CHECK(memcmp(&sent->payload[HAO_LINK_GET_INFO_RSP_NAME_OFFSET + 1U], "test-board", 10U) == 0);

    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, 0x0040U, 9U, NULL, 0U, 0U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, 0x0040U, 9U, HAO_LINK_STATUS_UNKNOWN_MSG));
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_BOOT, 10U, NULL, 0U, 0U); /* an event id */
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_BOOT, 10U, HAO_LINK_STATUS_UNKNOWN_MSG));
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_HEARTBEAT, 11U, hello, 1U, 0U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_HEARTBEAT, 11U, HAO_LINK_STATUS_BAD_LENGTH));

    /* Reserved bit 3 (kept for signing) → unsupported. */
    send_full(LINK_USB, HAO_LINK_ADDRESS_HOST, DEVICE_ADDRESS, 0x08U, HAO_LINK_MSG_PING, 12U, NULL, 0U, 0U, 0U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, 12U, HAO_LINK_STATUS_UNSUPPORTED));
    send_full(LINK_USB, HAO_LINK_ADDRESS_HOST, DEVICE_ADDRESS, 0U, HAO_LINK_MSG_PING, 13U, NULL, 0U, 0x01U, 0U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, 13U, HAO_LINK_STATUS_UNSUPPORTED));

    /* Ignored: src not a host address, another dst, no_reply, broadcast of a non-broadcast message. */
    before = s_sent_count;
    send_request(LINK_USB, 0x05U, HAO_LINK_MSG_PING, 14U, NULL, 0U, 0U);
    send_full(LINK_USB, HAO_LINK_ADDRESS_HOST, 0x02U, 0U, HAO_LINK_MSG_PING, 15U, NULL, 0U, 0U, 0U);
    send_full(LINK_USB, HAO_LINK_ADDRESS_HOST, DEVICE_ADDRESS, HAO_LINK_FLAG_NO_REPLY, HAO_LINK_MSG_PING, 16U, NULL,
              0U, 0U, 0U);
    send_full(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_ADDRESS_BROADCAST, 0U, HAO_LINK_MSG_GET_INFO, 17U, NULL, 0U,
              0U, 0U);
    send_full(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_ADDRESS_BROADCAST, 0U, MSG_MOVE_BY, 18U, NULL, 0U, 0U, 0U);
    CHECK(s_sent_count == before);
    CHECK(s_move_by_count == 1U); /* broadcast OK: runs, no response */

    /* Bytes on a closed link are ignored. */
    HaoLink_DeviceCloseLink(&s_device, LINK_BLE);
    send_request(LINK_BLE, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, 19U, NULL, 0U, 0U);
    CHECK(s_sent_count == before);
}

static void test_stop_all(void)
{
    size_t before;

    Test_Section("StopAll always runs");
    start_device();
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_STOP_ALL, 1U, NULL, 0U, 0U);
    CHECK(s_stop_all_count == 1U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_STOP_ALL, 1U, HAO_LINK_STATUS_OK));
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_STOP_ALL, 1U, NULL, 0U, 10U); /* same txn: runs */
    CHECK(s_stop_all_count == 2U);
    send_full(LINK_USB, HAO_LINK_ADDRESS_HOST, DEVICE_ADDRESS, 0x80U, HAO_LINK_MSG_STOP_ALL, 2U, (const uint8_t *)"x",
              1U, 0x7FU, 20U);
    CHECK(s_stop_all_count == 3U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_STOP_ALL, 2U, HAO_LINK_STATUS_OK));
    before = s_sent_count;
    send_request(LINK_USB, 0x05U, HAO_LINK_MSG_STOP_ALL, 3U, NULL, 0U, 30U); /* bad src: runs, no answer */
    send_full(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_ADDRESS_BROADCAST, 0U, HAO_LINK_MSG_STOP_ALL, 4U, NULL, 0U,
              0U, 40U);
    CHECK(s_stop_all_count == 5U);
    CHECK(s_sent_count == before);
}

static void test_watchdog_per_host(void)
{
    uint32_t now_ms;
    size_t before;
    const sent_frame_t *fault;

    Test_Section("one watchdog per host");
    start_device();
    /* The phone (BLE) arms 300 ms; the PC (USB) only watches and keeps pinging. */
    send_heartbeat(LINK_BLE, HAO_LINK_ADDRESS_HOST, WATCHDOG_MS, 1U, 0U);
    CHECK(is_last_response(LINK_BLE, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_HEARTBEAT, 1U, HAO_LINK_STATUS_OK));
    for (now_ms = 50U; now_ms < WATCHDOG_MS; now_ms += 50U) {
        send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, (uint16_t)now_ms, NULL, 0U, now_ms);
        HaoLink_DeviceTick(&s_device, now_ms);
    }
    CHECK(s_stop_all_count == 0U);
    before = s_sent_count;
    HaoLink_DeviceTick(&s_device, WATCHDOG_MS);
    CHECK(s_stop_all_count == 1U); /* the PC's traffic did not keep the device moving */
    CHECK(count_events(HAO_LINK_MSG_FAULT, before) == 2U); /* on USB and on BLE */
    fault = &s_sent[before];
    CHECK(HaoLink_GetU16(&fault->payload[HAO_LINK_FAULT_EVT_FAULT_CODE_OFFSET]) == HAO_LINK_FAULT_CODE_LINK_LOST);
    CHECK(fault->payload[HAO_LINK_FAULT_EVT_IS_ACTIVE_OFFSET] == 1U);
    CHECK(fault->payload[HAO_LINK_FAULT_EVT_DETAIL_OFFSET] == HAO_LINK_ADDRESS_HOST);
    CHECK(fault->header.dst == HAO_LINK_ADDRESS_HOST);
    CHECK(s_sent[before].header.txn == s_sent[before + 1U].header.txn); /* one counter for every link */
    HaoLink_DeviceTick(&s_device, WATCHDOG_MS + 1000U);
    CHECK(s_stop_all_count == 1U); /* disarmed after it ran out */

    /* Two hosts arm; only the one that goes quiet stops the device, the other stays armed. */
    start_device();
    send_heartbeat(LINK_USB, HAO_LINK_ADDRESS_HOST, WATCHDOG_MS, 1U, 0U);
    send_heartbeat(LINK_BLE, SECOND_HOST, WATCHDOG_MS, 1U, 0U);
    send_heartbeat(LINK_USB, HAO_LINK_ADDRESS_HOST, WATCHDOG_MS, 2U, 200U);
    HaoLink_DeviceTick(&s_device, 300U);
    CHECK(s_stop_all_count == 1U);
    CHECK(s_sent[s_sent_count - 1U].payload[HAO_LINK_FAULT_EVT_DETAIL_OFFSET] == SECOND_HOST);
    HaoLink_DeviceTick(&s_device, 499U);
    CHECK(s_stop_all_count == 1U);
    HaoLink_DeviceTick(&s_device, 500U);
    CHECK(s_stop_all_count == 2U);

    /* timeout 0 disarms; no_reply heartbeats keep it fed. */
    start_device();
    send_heartbeat(LINK_USB, HAO_LINK_ADDRESS_HOST, WATCHDOG_MS, 1U, 0U);
    send_heartbeat(LINK_USB, HAO_LINK_ADDRESS_HOST, 0U, 2U, 100U);
    HaoLink_DeviceTick(&s_device, 5000U);
    CHECK(s_stop_all_count == 0U);
    send_heartbeat(LINK_USB, HAO_LINK_ADDRESS_HOST, WATCHDOG_MS, 3U, 5000U);
    for (now_ms = 5100U; now_ms <= 6000U; now_ms += 100U) {
        uint8_t payload[2];

        HaoLink_PutU16(payload, WATCHDOG_MS);
        send_full(LINK_USB, HAO_LINK_ADDRESS_HOST, DEVICE_ADDRESS, HAO_LINK_FLAG_NO_REPLY, HAO_LINK_MSG_HEARTBEAT,
                  (uint16_t)now_ms, payload, 2U, 0U, now_ms);
        HaoLink_DeviceTick(&s_device, now_ms);
    }
    CHECK(s_stop_all_count == 0U);

    /* The shortest watchdog, 1 ms, also arms. */
    send_heartbeat(LINK_BLE, HAO_LINK_ADDRESS_HOST, 1U, 9U, 6000U);
    HaoLink_DeviceTick(&s_device, 6001U);
    CHECK(s_stop_all_count == 1U);
    s_stop_all_count = 0U;

    /* A host that disconnects while armed still stops the device. */
    HaoLink_DeviceCloseLink(&s_device, LINK_USB);
    HaoLink_DeviceTick(&s_device, 6299U);
    CHECK(s_stop_all_count == 0U);
    HaoLink_DeviceTick(&s_device, 6300U);
    CHECK(s_stop_all_count == 1U);
}

static void test_host_slots(void)
{
    uint8_t host;
    uint16_t txn = 1U;

    Test_Section("host slots");
    start_device();
    for (host = 0U; host < HAO_LINK_HOST_SLOTS; host++) {
        send_heartbeat(LINK_BLE, (uint8_t)(HAO_LINK_ADDRESS_EXTRA_HOST_FIRST + host), 1000U, txn++, 0U);
    }
    /* Every slot holds an armed watchdog: a newcomer gets busy, but StopAll still runs. */
    send_request(LINK_BLE, HAO_LINK_ADDRESS_EXTRA_HOST_LAST, HAO_LINK_MSG_PING, txn, NULL, 0U, 10U);
    CHECK(is_last_response(LINK_BLE, HAO_LINK_ADDRESS_EXTRA_HOST_LAST, HAO_LINK_MSG_PING, txn, HAO_LINK_STATUS_BUSY));
    txn++;
    send_request(LINK_BLE, HAO_LINK_ADDRESS_EXTRA_HOST_LAST, HAO_LINK_MSG_STOP_ALL, txn, NULL, 0U, 10U);
    CHECK(s_stop_all_count == 1U);
    CHECK(is_last_response(LINK_BLE, HAO_LINK_ADDRESS_EXTRA_HOST_LAST, HAO_LINK_MSG_STOP_ALL, txn, HAO_LINK_STATUS_OK));
    txn++;
    /* One host disarms: its slot can be reused. */
    send_heartbeat(LINK_BLE, HAO_LINK_ADDRESS_EXTRA_HOST_FIRST, 0U, txn++, 20U);
    send_request(LINK_BLE, HAO_LINK_ADDRESS_EXTRA_HOST_LAST, HAO_LINK_MSG_PING, txn, NULL, 0U, 30U);
    CHECK(is_last_response(LINK_BLE, HAO_LINK_ADDRESS_EXTRA_HOST_LAST, HAO_LINK_MSG_PING, txn, HAO_LINK_STATUS_OK));
    txn++;

    /* Unarmed hosts: the least recently used slot is reused, so there is always room. */
    start_device();
    for (host = 0U; host < (HAO_LINK_HOST_SLOTS + 3U); host++) {
        send_request(LINK_BLE, (uint8_t)(HAO_LINK_ADDRESS_EXTRA_HOST_FIRST + host), HAO_LINK_MSG_PING, txn, NULL, 0U,
                     (uint32_t)host * 10U);
        CHECK(is_last_response(LINK_BLE, (uint8_t)(HAO_LINK_ADDRESS_EXTRA_HOST_FIRST + host), HAO_LINK_MSG_PING, txn,
                               HAO_LINK_STATUS_OK));
        txn++;
    }
}

static void test_reply_cache(void)
{
    uint8_t begin[HAO_LINK_UPGRADE_BEGIN_REQ_MIN_LEN];
    size_t before;

    Test_Section("reply cache");
    memset(begin, 0, sizeof(begin));
    start_device();
    /* UpgradeBegin is repeat-unsafe: a retry is answered from the cache and does not erase again. */
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_UPGRADE_BEGIN, 5U, begin, sizeof(begin), 0U);
    CHECK(s_upgrade_begin_count == 1U);
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_UPGRADE_BEGIN, 5U, begin, sizeof(begin), 500U);
    CHECK(s_upgrade_begin_count == 1U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_UPGRADE_BEGIN, 5U, HAO_LINK_STATUS_OK));
    CHECK(HaoLink_GetU16(last_sent()->payload) == 1U); /* the first run's answer */

    /* The same txn from the same address on another link is another host: it runs. */
    send_request(LINK_BLE, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_UPGRADE_BEGIN, 5U, begin, sizeof(begin), 600U);
    CHECK(s_upgrade_begin_count == 2U);
    CHECK(is_last_response(LINK_BLE, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_UPGRADE_BEGIN, 5U, HAO_LINK_STATUS_OK));

    /* A new txn runs; an expired entry does not match (wired cache lifetime 2 s). */
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_UPGRADE_BEGIN, 6U, begin, sizeof(begin), 700U);
    CHECK(s_upgrade_begin_count == 3U);
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_UPGRADE_BEGIN, 6U, begin, sizeof(begin), 2700U);
    CHECK(s_upgrade_begin_count == 4U);

    /* no_reply requests are not cached. */
    before = s_move_by_count;
    send_full(LINK_USB, HAO_LINK_ADDRESS_HOST, DEVICE_ADDRESS, HAO_LINK_FLAG_NO_REPLY, MSG_MOVE_BY, 9U, NULL, 0U, 0U,
              3000U);
    send_full(LINK_USB, HAO_LINK_ADDRESS_HOST, DEVICE_ADDRESS, HAO_LINK_FLAG_NO_REPLY, MSG_MOVE_BY, 9U, NULL, 0U, 0U,
              3001U);
    CHECK(s_move_by_count == before + 2U);
}

static void test_long_job(void)
{
    uint8_t target[4] = {1U, 2U, 3U, 4U};
    const uint8_t result[] = {0x55U};
    hao_link_job_t job;
    const sent_frame_t *done;

    Test_Section("long job");
    start_device();
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 40U, target, 3U, 0U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 40U, HAO_LINK_STATUS_BAD_LENGTH));
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 41U, target, sizeof(target), 0U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 41U, HAO_LINK_STATUS_ACCEPTED));
    job = s_last_job;

    /* The retry is answered from the "last job" entry without running; another job gets busy. */
    s_last_request.txn = 0U;
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 41U, target, sizeof(target), 100U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 41U, HAO_LINK_STATUS_ACCEPTED));
    CHECK(s_last_request.txn == 0U);
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 42U, target, sizeof(target), 100U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 42U, HAO_LINK_STATUS_BUSY));

    /* The job ends: JobDone on every open link; a resend gets the final status and result. */
    CHECK(HaoLink_DeviceFinishJob(&s_device, &job, HAO_LINK_STATUS_OK, result, sizeof(result)));
    CHECK(count_events(HAO_LINK_MSG_JOB_DONE, s_sent_count - 2U) == 2U);
    done = last_sent();
    CHECK(HaoLink_GetU16(&done->payload[HAO_LINK_JOB_DONE_EVT_REQUEST_MSG_ID_OFFSET]) == MSG_MOVE);
    CHECK(HaoLink_GetU16(&done->payload[HAO_LINK_JOB_DONE_EVT_REQUEST_TXN_OFFSET]) == 41U);
    CHECK(done->payload[HAO_LINK_JOB_DONE_EVT_STATUS_OFFSET] == HAO_LINK_STATUS_OK);
    CHECK(done->payload[HAO_LINK_JOB_DONE_EVT_RESULT_OFFSET] == 0x55U);
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 41U, target, sizeof(target), 200U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 41U, HAO_LINK_STATUS_OK));
    CHECK((last_sent()->header.length == 1U) && (last_sent()->payload[0] == 0x55U));
    CHECK(!HaoLink_DeviceFinishJob(&s_device, &job, HAO_LINK_STATUS_OK, NULL, 0U)); /* already done */

    /* 60 s after the end the entry is gone: the same key is a new request. */
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 41U, target, sizeof(target), 200U + HAO_LINK_JOB_KEEP_MS);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, MSG_MOVE, 41U, HAO_LINK_STATUS_ACCEPTED));
    CHECK(s_last_request.txn == 41U);
}

static void test_events(void)
{
    const uint8_t boot[] = {HAO_LINK_RESET_REASON_POWER_ON};
    uint8_t stats_txn = 1U;
    const sent_frame_t *stats;

    Test_Section("events and stats");
    start_device();
    CHECK(HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_BOOT, boot, sizeof(boot)));
    CHECK(s_sent_count == 2U);
    CHECK((s_sent[0].link_id == LINK_USB) && (s_sent[1].link_id == LINK_BLE));
    CHECK((s_sent[0].header.txn == 0U) && (s_sent[0].header.dst == HAO_LINK_ADDRESS_HOST));
    CHECK((s_sent[0].header.flags & HAO_LINK_FLAGS_KIND_MASK) == HAO_LINK_KIND_EVENT);

    HaoLink_DeviceCloseLink(&s_device, LINK_BLE);
    CHECK(HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_LOG, boot, sizeof(boot)));
    CHECK((s_sent_count == 3U) && (s_sent[2].header.txn == 1U));

    s_is_link_failing[LINK_USB] = true;
    CHECK(!HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_LOG, boot, sizeof(boot)));
    s_is_link_failing[LINK_USB] = false;
    CHECK(HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_LOG, boot, sizeof(boot)));
    CHECK(last_sent()->header.txn == 3U); /* the lost event shows as a gap */

    {
        const uint8_t junk_crc[] = {0xA5U, 0x5AU, 0x01U, 0x00U, 0x00U, 0x00U, 0x01U, 0x00U, 0x01U, 0x00U,
                                    0x01U, 0x00U, 0x00U, 0x00U, 0x00U, 0x00U, 0x00U, 0x00U, 0x00U, 0x00U};
        HaoLink_DeviceReceive(&s_device, LINK_USB, junk_crc, sizeof(junk_crc), 0U);
    }
    HaoLink_DeviceCountOverflow(&s_device, 7U);
    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_GET_STATS, stats_txn, NULL, 0U, 1234U);
    CHECK(is_last_response(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_GET_STATS, stats_txn, HAO_LINK_STATUS_OK));
    stats = last_sent();
    CHECK(HaoLink_GetU32(&stats->payload[HAO_LINK_GET_STATS_RSP_UPTIME_MS_OFFSET]) == 1234U);
    CHECK(HaoLink_GetU32(&stats->payload[HAO_LINK_GET_STATS_RSP_RX_CRC_ERRORS_OFFSET]) == 1U);
    CHECK(HaoLink_GetU32(&stats->payload[HAO_LINK_GET_STATS_RSP_RX_OVERFLOWS_OFFSET]) == 7U);
    CHECK(HaoLink_GetU32(&stats->payload[HAO_LINK_GET_STATS_RSP_DROPPED_EVENTS_OFFSET]) == 1U);
    CHECK(HaoLink_GetU32(&stats->payload[HAO_LINK_GET_STATS_RSP_RX_FRAMES_OFFSET]) == 1U);
}

/* Part 1 §11: on a shared bus a device never talks on its own. Events wait until its next response
   there, then follow it at once, in order, with the same counter the other links saw. */
static void test_shared_bus(void)
{
    const uint8_t boot[] = {HAO_LINK_RESET_REASON_POWER_ON};
    uint8_t big[HAO_LINK_BUS_EVENT_PAYLOAD_MAX + 1U];
    size_t before;
    size_t i;

    Test_Section("shared bus (RS-485)");
    start_device();
    CHECK(HaoLink_DeviceOpenLink(&s_device, LINK_RS485, HAO_LINK_LINK_SHARED_BUS));
    CHECK(HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_BOOT, boot, sizeof(boot)));
    CHECK(HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_LOG, boot, sizeof(boot)));
    CHECK(s_sent_count == 4U); /* USB and BLE at once: 2 events x 2 links */
    for (i = 0U; i < s_sent_count; i++) {
        CHECK(s_sent[i].link_id != LINK_RS485);
    }

    send_request(LINK_USB, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, 1U, NULL, 0U, 10U);
    CHECK(s_sent_count == 5U); /* a response on another link does not open the bus */

    s_sent_count = 0U;
    send_request(LINK_RS485, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, 2U, NULL, 0U, 20U);
    CHECK(s_sent_count == 3U);
    CHECK((s_sent[0].link_id == LINK_RS485) && (s_sent[0].header.msg_id == HAO_LINK_MSG_PING));
    CHECK((s_sent[0].header.flags & HAO_LINK_FLAGS_KIND_MASK) == HAO_LINK_KIND_RESPONSE);
    CHECK((s_sent[1].link_id == LINK_RS485) && (s_sent[1].header.msg_id == HAO_LINK_MSG_BOOT));
    CHECK((s_sent[1].header.flags & HAO_LINK_FLAGS_KIND_MASK) == HAO_LINK_KIND_EVENT);
    CHECK((s_sent[1].header.txn == 0U) && (s_sent[2].header.txn == 1U));
    CHECK(s_sent[2].header.msg_id == HAO_LINK_MSG_LOG);

    s_sent_count = 0U;
    send_request(LINK_RS485, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, 3U, NULL, 0U, 30U);
    CHECK(s_sent_count == 1U); /* sent once only */

    /* no_reply and broadcast give no response, so no turn either */
    CHECK(HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_LOG, boot, sizeof(boot)));
    s_sent_count = 0U;
    send_full(LINK_RS485, HAO_LINK_ADDRESS_HOST, DEVICE_ADDRESS, HAO_LINK_KIND_REQUEST | HAO_LINK_FLAG_NO_REPLY,
              HAO_LINK_MSG_PING, 4U, NULL, 0U, 0U, 40U);
    send_full(LINK_RS485, HAO_LINK_ADDRESS_HOST, HAO_LINK_ADDRESS_BROADCAST, HAO_LINK_KIND_REQUEST,
              HAO_LINK_MSG_STOP_ALL, 5U, NULL, 0U, 0U, 41U);
    CHECK(s_sent_count == 0U);
    send_request(LINK_RS485, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, 6U, NULL, 0U, 42U);
    CHECK((s_sent_count == 2U) && (s_sent[1].header.msg_id == HAO_LINK_MSG_LOG));

    /* full queue and too-long payload: dropped on the bus only, counted once each */
    s_sent_count = 0U;
    for (i = 0U; i < HAO_LINK_BUS_EVENT_QUEUE; i++) {
        CHECK(HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_LOG, boot, sizeof(boot)));
    }
    before = s_sent_count;
    CHECK(!HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_LOG, boot, sizeof(boot)));
    CHECK(s_sent_count == before + 2U); /* USB and BLE still got it */
    memset(big, 0x11, sizeof(big));
    CHECK(!HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_LOG, big, sizeof(big)));
    CHECK(s_device.dropped_events == 2U);

    /* closing the bus drops what waits for it */
    HaoLink_DeviceCloseLink(&s_device, LINK_RS485);
    CHECK(s_device.bus_event_count == 0U);
    CHECK(HaoLink_DeviceOpenLink(&s_device, LINK_RS485, HAO_LINK_LINK_SHARED_BUS));
    s_sent_count = 0U;
    send_request(LINK_RS485, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, 7U, NULL, 0U, 50U);
    CHECK(s_sent_count == 1U);

    /* the watchdog still stops the device at once; the Fault waits for the next poll */
    send_heartbeat(LINK_RS485, HAO_LINK_ADDRESS_HOST, WATCHDOG_MS, 8U, 60U);
    s_sent_count = 0U;
    s_stop_all_count = 0U;
    HaoLink_DeviceTick(&s_device, 60U + WATCHDOG_MS);
    CHECK(s_stop_all_count == 1U);
    CHECK(count_events(HAO_LINK_MSG_FAULT, 0U) == 2U); /* USB and BLE */
    s_sent_count = 0U;
    send_request(LINK_RS485, HAO_LINK_ADDRESS_HOST, HAO_LINK_MSG_PING, 9U, NULL, 0U, 70U + WATCHDOG_MS);
    CHECK((s_sent_count == 2U) && (s_sent[1].header.msg_id == HAO_LINK_MSG_FAULT));
    CHECK(s_sent[1].payload[HAO_LINK_FAULT_EVT_DETAIL_OFFSET] == HAO_LINK_ADDRESS_HOST);
}

static void test_init_checks(void)
{
    hao_link_device_config_t config;
    hao_link_device_t device;

    Test_Section("init checks");
    memset(&config, 0, sizeof(config));
    config.send = fake_send;
    config.stop_all = fake_stop_all;
    config.address = HAO_LINK_ADDRESS_EXTRA_HOST_FIRST; /* a host address */
    CHECK(!HaoLink_DeviceInit(&device, &config));
    config.address = HAO_LINK_ADDRESS_DEVICE_LAST;
    CHECK(HaoLink_DeviceInit(&device, &config));
    config.stop_all = NULL;
    CHECK(!HaoLink_DeviceInit(&device, &config));
    CHECK(!HaoLink_DeviceOpenLink(&device, HAO_LINK_MAX_LINKS, HAO_LINK_LINK_WIRED));
}

static uint32_t next_random(uint32_t *seed)
{
    *seed = (*seed * 1103515245U) + 12345U;
    return *seed >> 16;
}

/* Random bytes, and valid frames with random fields, must never crash the device (run under the
   sanitizers), and StopAll must run every time it arrives. */
static void test_random_input(void)
{
    static const uint16_t msg_ids[] = {HAO_LINK_MSG_PING, HAO_LINK_MSG_GET_INFO, HAO_LINK_MSG_HEARTBEAT,
                                       HAO_LINK_MSG_GET_STATS, HAO_LINK_MSG_STOP_ALL, HAO_LINK_MSG_UPGRADE_BEGIN,
                                       HAO_LINK_MSG_LOG, MSG_MOVE, MSG_MOVE_BY, 0x7777U};
    static const uint8_t sources[] = {HAO_LINK_ADDRESS_HOST, 0xE1U, 0xE2U, 0x05U, HAO_LINK_ADDRESS_BROADCAST};
    static const uint8_t destinations[] = {DEVICE_ADDRESS, HAO_LINK_ADDRESS_BROADCAST, 0x02U};
    uint32_t seed = 12345U;
    uint8_t bytes[64];
    uint32_t round;
    uint32_t stop_all_sent = 0U;
    size_t i;

    Test_Section("random input");
    start_device();
    for (round = 0U; round < 20000U; round++) {
        size_t len;
        uint16_t msg_id = msg_ids[next_random(&seed) % (sizeof(msg_ids) / sizeof(msg_ids[0]))];
        uint8_t src = sources[next_random(&seed) % sizeof(sources)];
        uint8_t dst = destinations[next_random(&seed) % sizeof(destinations)];
        uint8_t flags = (uint8_t)(next_random(&seed) % 3U);

        if ((next_random(&seed) % 4U) == 0U) {
            flags = (uint8_t)(flags | HAO_LINK_FLAG_NO_REPLY);
        }
        if ((next_random(&seed) % 8U) == 0U) {
            flags = (uint8_t)(flags | 0x08U);
        }
        len = (size_t)(next_random(&seed) % 12U);
        for (i = 0U; i < len; i++) {
            bytes[i] = (uint8_t)next_random(&seed);
        }
        if ((msg_id == HAO_LINK_MSG_STOP_ALL) && ((flags & HAO_LINK_FLAGS_KIND_MASK) == HAO_LINK_KIND_REQUEST) &&
            (dst != 0x02U)) {
            stop_all_sent++;
        }
        s_sent_count = 0U;
        send_full((uint8_t)(round % 2U), src, dst, flags, msg_id, (uint16_t)next_random(&seed), bytes, len, 0U, round);
        if ((round % 97U) == 0U) {
            (void)HaoLink_DeviceFinishJob(&s_device, &s_last_job, HAO_LINK_STATUS_OK, bytes, 1U);
        }
        HaoLink_DeviceTick(&s_device, round);

        seed = (seed * 1103515245U) + 12345U;
        len = (size_t)((seed >> 16) % sizeof(bytes));
        for (i = 0U; i < len; i++) {
            seed = (seed * 1103515245U) + 12345U;
            bytes[i] = (uint8_t)(seed >> 16);
            if ((bytes[i] & 0x0FU) == 0U) {
                bytes[i] = HAO_LINK_MAGIC_FIRST;
            }
        }
        s_sent_count = 0U;
        HaoLink_DeviceReceive(&s_device, (uint8_t)(round % 2U), bytes, len, round);
        HaoLink_DeviceTick(&s_device, round);
    }
    CHECK(s_stop_all_count >= stop_all_sent); /* watchdogs may add more */
    CHECK(stop_all_sent > 100U);
}

void TestDevice_Run(void)
{
    test_basics();
    test_stop_all();
    test_watchdog_per_host();
    test_host_slots();
    test_reply_cache();
    test_long_job();
    test_events();
    test_shared_bus();
    test_init_checks();
    test_random_input();
}
