#include "haolink_device.h"

#include <string.h>

#define WIRED_CACHE_LIFETIME_MS 2000U
#define WIRED_BYTE_TIMEOUT_MS 100U
#define NETWORK_CACHE_LIFETIME_MS 10000U
#define NETWORK_BYTE_TIMEOUT_MS 1000U
#define MAX_NAME_LEN 255U
#define JOB_DONE_FIXED_LEN 5U
#define FAULT_LINK_LOST_LEN 4U /* fault_code u16, is_active, detail = host address */

static const hao_link_message_info_t s_core_messages[] = {HAO_LINK_MESSAGE_LIST(HAO_LINK_MESSAGE_INFO_ROW)};

#define CORE_MESSAGE_COUNT (sizeof(s_core_messages) / sizeof(s_core_messages[0]))

/* ── Helpers ── */

static bool has_passed(uint32_t now_ms, uint32_t start_ms, uint32_t duration_ms)
{
    return (uint32_t)(now_ms - start_ms) >= duration_ms;
}

static const hao_link_message_info_t *find_message(const hao_link_device_t *device, uint16_t msg_id)
{
    size_t i;

    for (i = 0U; i < CORE_MESSAGE_COUNT; i++) {
        if (s_core_messages[i].msg_id == msg_id) {
            return &s_core_messages[i];
        }
    }
    for (i = 0U; i < device->config.project_message_count; i++) {
        if (device->config.project_messages[i].msg_id == msg_id) {
            return &device->config.project_messages[i];
        }
    }
    return NULL;
}

static bool send_frame(hao_link_device_t *device, uint8_t link_id, const hao_link_header_t *header,
                       const uint8_t *payload, size_t payload_len)
{
    size_t frame_len = HaoLink_FrameBuild(header, payload, payload_len, device->send_buffer,
                                          sizeof(device->send_buffer));

    if (frame_len == 0U) {
        return false;
    }
    if (!device->config.send(device->config.context, link_id, device->send_buffer, frame_len)) {
        return false;
    }
    device->tx_frames++;
    return true;
}

static void fill_event_header(const hao_link_device_t *device, uint16_t msg_id, uint16_t txn,
                              hao_link_header_t *header)
{
    memset(header, 0, sizeof(*header));
    header->version = HAO_LINK_PROTOCOL_VERSION;
    header->flags = HAO_LINK_KIND_EVENT;
    header->msg_id = msg_id;
    header->txn = txn;
    header->dst = HAO_LINK_ADDRESS_HOST;
    header->src = device->config.address;
}

/* Removes the queued events of one link, keeping the order of the others. When is_sending, they go out
   first: this device holds the bus right after its own response (Part 1 §11). */
static void take_bus_events(hao_link_device_t *device, uint8_t link_id, bool is_sending)
{
    size_t kept = 0U;
    size_t i;

    for (i = 0U; i < device->bus_event_count; i++) {
        const hao_link_bus_event_t *event = &device->bus_events[i];

        if (event->link_id != link_id) {
            if (kept != i) {
                device->bus_events[kept] = *event;
            }
            kept++;
        } else if (is_sending) {
            hao_link_header_t header;

            fill_event_header(device, event->msg_id, event->txn, &header);
            if (!send_frame(device, link_id, &header, event->payload, event->payload_len)) {
                device->dropped_events++;
            }
        }
    }
    device->bus_event_count = kept;
}

static void send_response(hao_link_device_t *device, uint8_t link_id, const hao_link_header_t *request,
                          uint8_t status, const uint8_t *payload, size_t payload_len)
{
    hao_link_header_t header;

    memset(&header, 0, sizeof(header));
    header.version = HAO_LINK_PROTOCOL_VERSION;
    header.flags = HAO_LINK_KIND_RESPONSE;
    header.msg_id = request->msg_id;
    header.txn = request->txn;
    header.dst = request->src;
    header.src = device->config.address;
    header.status = status;
    if (send_frame(device, link_id, &header, payload, payload_len) && device->links[link_id].is_shared_bus) {
        take_bus_events(device, link_id, true);
    }
}

static void clear_slot(hao_link_host_slot_t *slot)
{
    uint16_t generation = (uint16_t)(slot->generation + 1U);

    memset(slot, 0, sizeof(*slot));
    slot->generation = generation;
}

static bool is_slot_held(const hao_link_host_slot_t *slot)
{
    return slot->is_watchdog_armed || (slot->job_state == HAO_LINK_JOB_RUNNING);
}

/* Finds the host's slot, or takes one: a free slot first, else the least recently used one that holds
   no armed watchdog and no running job (Part 1 §9.4 rule 6). NULL: every slot is held. */
static hao_link_host_slot_t *find_or_take_slot(hao_link_device_t *device, uint8_t link_id, uint8_t address)
{
    size_t i;
    hao_link_host_slot_t *oldest = NULL;

    for (i = 0U; i < HAO_LINK_HOST_SLOTS; i++) {
        hao_link_host_slot_t *slot = &device->slots[i];

        if (slot->is_used && (slot->link_id == link_id) && (slot->address == address)) {
            return slot;
        }
    }
    for (i = 0U; i < HAO_LINK_HOST_SLOTS; i++) {
        hao_link_host_slot_t *slot = &device->slots[i];

        if (!slot->is_used) {
            oldest = slot;
            break;
        }
        if (!is_slot_held(slot) &&
            ((oldest == NULL) ||
             ((uint32_t)(device->now_ms - slot->last_used_ms) > (uint32_t)(device->now_ms - oldest->last_used_ms)))) {
            oldest = slot;
        }
    }
    if (oldest == NULL) {
        return NULL;
    }
    clear_slot(oldest);
    oldest->is_used = true;
    oldest->link_id = link_id;
    oldest->address = address;
    return oldest;
}

static uint8_t slot_index(const hao_link_device_t *device, const hao_link_host_slot_t *slot)
{
    return (uint8_t)(slot - device->slots);
}

/* ── Core messages handled here ── */

static uint8_t run_ping(const hao_link_request_t *request, hao_link_reply_t *reply)
{
    if (request->payload_len > reply->payload_size) {
        return HAO_LINK_STATUS_FAILED;
    }
    if (request->payload_len > 0U) {
        memcpy(reply->payload, request->payload, request->payload_len);
    }
    reply->payload_len = request->payload_len;
    return HAO_LINK_STATUS_OK;
}

static uint8_t run_get_info(const hao_link_device_t *device, hao_link_reply_t *reply)
{
    const hao_link_device_config_t *config = &device->config;
    size_t name_len = (config->name != NULL) ? strlen(config->name) : 0U;
    uint8_t *payload = reply->payload;

    payload[HAO_LINK_GET_INFO_RSP_PROTO_VERSION_OFFSET] = HAO_LINK_PROTOCOL_VERSION;
    payload[HAO_LINK_GET_INFO_RSP_FW_MAJOR_OFFSET] = config->fw_major;
    payload[HAO_LINK_GET_INFO_RSP_FW_MINOR_OFFSET] = config->fw_minor;
    payload[HAO_LINK_GET_INFO_RSP_FW_PATCH_OFFSET] = config->fw_patch;
    HaoLink_PutU16(&payload[HAO_LINK_GET_INFO_RSP_MAX_PAYLOAD_OFFSET], (uint16_t)HAO_LINK_MAX_PAYLOAD);
    HaoLink_PutU16(&payload[HAO_LINK_GET_INFO_RSP_DEVICE_TYPE_OFFSET], config->device_type);
    HaoLink_PutU32(&payload[HAO_LINK_GET_INFO_RSP_SCHEMA_CRC_OFFSET], config->schema_crc);
    memcpy(&payload[HAO_LINK_GET_INFO_RSP_UID_OFFSET], config->uid, HAO_LINK_GET_INFO_RSP_UID_SIZE);
    payload[HAO_LINK_GET_INFO_RSP_NAME_OFFSET] = (uint8_t)name_len;
    if (name_len > 0U) {
        memcpy(&payload[HAO_LINK_GET_INFO_RSP_NAME_OFFSET + 1U], config->name, name_len);
    }
    reply->payload_len = (uint16_t)(HAO_LINK_GET_INFO_RSP_MIN_LEN + name_len);
    return HAO_LINK_STATUS_OK;
}

static uint8_t run_heartbeat(hao_link_device_t *device, hao_link_host_slot_t *slot, const hao_link_request_t *request)
{
    uint16_t timeout_ms = HaoLink_GetU16(&request->payload[HAO_LINK_HEARTBEAT_REQ_TIMEOUT_MS_OFFSET]);

    slot->is_watchdog_armed = (timeout_ms > 0U);
    slot->watchdog_timeout_ms = timeout_ms;
    slot->watchdog_fed_ms = device->now_ms;
    return HAO_LINK_STATUS_OK;
}

static uint32_t sum_receivers(const hao_link_device_t *device, bool is_crc)
{
    size_t i;
    uint32_t total = 0U;

    for (i = 0U; i < HAO_LINK_MAX_LINKS; i++) {
        const hao_link_receiver_t *receiver = &device->links[i].receiver;

        total += is_crc ? receiver->crc_errors : (receiver->bad_headers + receiver->timeouts);
    }
    return total;
}

static uint8_t run_get_stats(const hao_link_device_t *device, hao_link_reply_t *reply)
{
    uint8_t *payload = reply->payload;

    HaoLink_PutU32(&payload[HAO_LINK_GET_STATS_RSP_UPTIME_MS_OFFSET], device->now_ms);
    HaoLink_PutU32(&payload[HAO_LINK_GET_STATS_RSP_RX_FRAMES_OFFSET], device->rx_frames);
    HaoLink_PutU32(&payload[HAO_LINK_GET_STATS_RSP_TX_FRAMES_OFFSET], device->tx_frames);
    HaoLink_PutU32(&payload[HAO_LINK_GET_STATS_RSP_RX_CRC_ERRORS_OFFSET], sum_receivers(device, true));
    HaoLink_PutU32(&payload[HAO_LINK_GET_STATS_RSP_RX_BAD_FRAMES_OFFSET],
                   sum_receivers(device, false) + device->rx_bad_frames_device);
    HaoLink_PutU32(&payload[HAO_LINK_GET_STATS_RSP_RX_OVERFLOWS_OFFSET], device->rx_overflows);
    HaoLink_PutU32(&payload[HAO_LINK_GET_STATS_RSP_DROPPED_EVENTS_OFFSET], device->dropped_events);
    reply->payload_len = HAO_LINK_GET_STATS_RSP_MIN_LEN;
    return HAO_LINK_STATUS_OK;
}

static uint8_t run_request(hao_link_device_t *device, hao_link_host_slot_t *slot, const hao_link_request_t *request,
                           hao_link_reply_t *reply)
{
    switch (request->msg_id) {
    case HAO_LINK_MSG_PING:
        return run_ping(request, reply);
    case HAO_LINK_MSG_GET_INFO:
        return run_get_info(device, reply);
    case HAO_LINK_MSG_HEARTBEAT:
        return run_heartbeat(device, slot, request);
    case HAO_LINK_MSG_GET_STATS:
        return run_get_stats(device, reply);
    default:
        break;
    }
    if (device->config.handle_request == NULL) {
        return HAO_LINK_STATUS_UNKNOWN_MSG;
    }
    return device->config.handle_request(device->config.context, request, reply);
}

/* ── Request handling (Part 1 §5, §8.3, §9) ── */

static bool has_reserved_bits(const hao_link_header_t *header)
{
    return ((header->flags & HAO_LINK_FLAGS_RESERVED_MASK) != 0U) || (header->reserved[0] != 0U) ||
           (header->reserved[1] != 0U) || (header->reserved[2] != 0U);
}

/* StopAll always runs: whatever its src, reserved bits, payload or the reply cache (Part 2 §5.6). */
static void handle_stop_all(hao_link_device_t *device, uint8_t link_id, const hao_link_header_t *header,
                            bool is_reply_allowed)
{
    device->config.stop_all(device->config.context);
    if (!HaoLink_IsHostAddress(header->src)) {
        device->rx_bad_frames_device++;
        return;
    }
    if (has_reserved_bits(header)) {
        device->rx_bad_frames_device++;
    }
    if (is_reply_allowed) {
        send_response(device, link_id, header, HAO_LINK_STATUS_OK, NULL, 0U);
    }
}

/* Answers a retry from the "last job" entry or the "last response" entry. true: answered (or matched
   without a reply), so the request must not run again (§9.4 rule 1). */
static bool answer_from_cache(hao_link_device_t *device, hao_link_host_slot_t *slot, uint8_t link_id,
                              const hao_link_header_t *header, const hao_link_message_info_t *message,
                              bool is_reply_allowed)
{
    uint32_t lifetime_ms = device->links[link_id].reply_cache_lifetime_ms;

    if ((slot->job_state == HAO_LINK_JOB_DONE) && has_passed(device->now_ms, slot->job_ended_ms, HAO_LINK_JOB_KEEP_MS)) {
        slot->job_state = HAO_LINK_JOB_NONE;
    }
    if (slot->has_last_response && has_passed(device->now_ms, slot->last_response_sent_ms, lifetime_ms)) {
        slot->has_last_response = false;
    }
    if ((slot->job_state != HAO_LINK_JOB_NONE) && (slot->job_msg_id == header->msg_id) &&
        (slot->job_txn == header->txn)) {
        if (is_reply_allowed) {
            if (slot->job_state == HAO_LINK_JOB_RUNNING) {
                send_response(device, link_id, header, HAO_LINK_STATUS_ACCEPTED, NULL, 0U);
            } else {
                send_response(device, link_id, header, slot->job_status, slot->job_result, slot->job_result_len);
            }
        }
        return true;
    }
    if ((message != NULL) && !message->is_repeat_safe && slot->has_last_response &&
        (slot->last_response_msg_id == header->msg_id) && (slot->last_response_txn == header->txn)) {
        if (is_reply_allowed) {
            send_response(device, link_id, header, slot->last_response_status, slot->last_response_payload,
                          slot->last_response_len);
        }
        return true;
    }
    return false;
}

static void handle_request(hao_link_device_t *device, uint8_t link_id, const hao_link_header_t *header,
                           const uint8_t *payload)
{
    bool is_broadcast = (header->dst == HAO_LINK_ADDRESS_BROADCAST);
    bool is_no_reply = ((header->flags & HAO_LINK_FLAG_NO_REPLY) != 0U);
    bool is_reply_allowed = !is_broadcast && !is_no_reply;
    const hao_link_message_info_t *message;
    hao_link_host_slot_t *slot;
    hao_link_request_t request;
    hao_link_reply_t reply;
    uint8_t status;

    if (header->msg_id == HAO_LINK_MSG_STOP_ALL) {
        handle_stop_all(device, link_id, header, is_reply_allowed);
        return;
    }
    if (!HaoLink_IsHostAddress(header->src)) {
        device->rx_bad_frames_device++;
        return;
    }
    if (has_reserved_bits(header)) {
        device->rx_bad_frames_device++;
        if (is_reply_allowed) {
            send_response(device, link_id, header, HAO_LINK_STATUS_UNSUPPORTED, NULL, 0U);
        }
        return;
    }
    message = find_message(device, header->msg_id);
    if (is_broadcast && ((message == NULL) || message->is_event || !message->is_broadcast_ok)) {
        return;
    }
    slot = find_or_take_slot(device, link_id, header->src);
    if (slot == NULL) {
        if (is_reply_allowed) {
            send_response(device, link_id, header, HAO_LINK_STATUS_BUSY, NULL, 0U);
        }
        return;
    }
    slot->last_used_ms = device->now_ms;
    if (answer_from_cache(device, slot, link_id, header, message, is_reply_allowed)) {
        return;
    }
    if ((message == NULL) || message->is_event) {
        status = HAO_LINK_STATUS_UNKNOWN_MSG;
        reply.payload_len = 0U;
    } else if (header->length < message->min_len) {
        status = HAO_LINK_STATUS_BAD_LENGTH;
        reply.payload_len = 0U;
    } else {
        memset(&request, 0, sizeof(request));
        request.link_id = link_id;
        request.host_address = header->src;
        request.msg_id = header->msg_id;
        request.txn = header->txn;
        request.payload = payload;
        request.payload_len = header->length;
        request.is_broadcast = is_broadcast;
        request.is_no_reply = is_no_reply;
        request.is_job_running = (slot->job_state == HAO_LINK_JOB_RUNNING);
        request.job.slot_index = slot_index(device, slot);
        request.job.slot_generation = slot->generation;
        request.job.msg_id = header->msg_id;
        request.job.txn = header->txn;
        reply.payload = device->reply_payload;
        reply.payload_size = message->is_repeat_safe ? (uint16_t)HAO_LINK_MAX_PAYLOAD
                                                     : (uint16_t)HAO_LINK_CACHED_RESPONSE_MAX;
        reply.payload_len = 0U;
        status = run_request(device, slot, &request, &reply);
        if (reply.payload_len > reply.payload_size) {
            status = HAO_LINK_STATUS_FAILED;
            reply.payload_len = 0U;
        }
        if (status == HAO_LINK_STATUS_ACCEPTED) {
            if (request.is_job_running) {
                status = HAO_LINK_STATUS_BUSY; /* the handler broke §9.5 rule 4; never track two jobs */
                reply.payload_len = 0U;
            } else {
                slot->job_state = HAO_LINK_JOB_RUNNING;
                slot->job_msg_id = header->msg_id;
                slot->job_txn = header->txn;
            }
        }
        if (!message->is_repeat_safe && is_reply_allowed) {
            slot->has_last_response = true;
            slot->last_response_msg_id = header->msg_id;
            slot->last_response_txn = header->txn;
            slot->last_response_status = status;
            slot->last_response_len = reply.payload_len;
            slot->last_response_sent_ms = device->now_ms;
            if (reply.payload_len > 0U) {
                memcpy(slot->last_response_payload, device->reply_payload, reply.payload_len);
            }
        }
    }
    if (is_reply_allowed) {
        send_response(device, link_id, header, status, device->reply_payload, reply.payload_len);
    }
}

static void handle_frame(void *context, const uint8_t *frame, size_t frame_len)
{
    hao_link_device_t *device = (hao_link_device_t *)context;
    hao_link_header_t header;

    (void)frame_len;
    device->rx_frames++;
    HaoLink_HeaderRead(frame, &header);
    if ((header.flags & HAO_LINK_FLAGS_KIND_MASK) != HAO_LINK_KIND_REQUEST) {
        return; /* a device ignores responses and events */
    }
    if ((header.dst != device->config.address) && (header.dst != HAO_LINK_ADDRESS_BROADCAST)) {
        return;
    }
    handle_request(device, device->current_link_id, &header, &frame[HAO_LINK_HEADER_SIZE]);
}

/* ── Public ── */

bool HaoLink_DeviceInit(hao_link_device_t *device, const hao_link_device_config_t *config)
{
    size_t name_len;
    size_t i;

    memset(device, 0, sizeof(*device));
    if ((config == NULL) || (config->send == NULL) || (config->stop_all == NULL)) {
        return false;
    }
    if ((config->address < HAO_LINK_ADDRESS_DEVICE_FIRST) || (config->address > HAO_LINK_ADDRESS_DEVICE_LAST)) {
        return false;
    }
    if ((config->project_message_count > 0U) && (config->project_messages == NULL)) {
        return false;
    }
    name_len = (config->name != NULL) ? strlen(config->name) : 0U;
    if ((name_len > MAX_NAME_LEN) || ((HAO_LINK_GET_INFO_RSP_MIN_LEN + name_len) > HAO_LINK_MAX_PAYLOAD)) {
        return false;
    }
    device->config = *config;
    for (i = 0U; i < HAO_LINK_HOST_SLOTS; i++) {
        clear_slot(&device->slots[i]);
    }
    return true;
}

bool HaoLink_DeviceOpenLink(hao_link_device_t *device, uint8_t link_id, hao_link_link_class_t link_class)
{
    hao_link_link_t *link;
    bool is_network = (link_class == HAO_LINK_LINK_NETWORK);

    if (link_id >= HAO_LINK_MAX_LINKS) {
        return false;
    }
    link = &device->links[link_id];
    if (link->is_open) {
        return true;
    }
    link->reply_cache_lifetime_ms = is_network ? NETWORK_CACHE_LIFETIME_MS : WIRED_CACHE_LIFETIME_MS;
    if (link->receiver.buffer == NULL) {
        if (!HaoLink_ReceiverInit(&link->receiver, link->receive_buffer, sizeof(link->receive_buffer),
                                  (uint16_t)HAO_LINK_MAX_PAYLOAD, 0U)) {
            return false;
        }
    }
    link->receiver.byte_timeout_ms = is_network ? NETWORK_BYTE_TIMEOUT_MS : WIRED_BYTE_TIMEOUT_MS;
    HaoLink_ReceiverReset(&link->receiver);
    link->is_shared_bus = (link_class == HAO_LINK_LINK_SHARED_BUS);
    link->is_open = true;
    return true;
}

void HaoLink_DeviceCloseLink(hao_link_device_t *device, uint8_t link_id)
{
    size_t i;

    if (link_id >= HAO_LINK_MAX_LINKS) {
        return;
    }
    device->links[link_id].is_open = false;
    HaoLink_ReceiverReset(&device->links[link_id].receiver);
    take_bus_events(device, link_id, false);
    for (i = 0U; i < HAO_LINK_HOST_SLOTS; i++) {
        hao_link_host_slot_t *slot = &device->slots[i];

        if (slot->is_used && (slot->link_id == link_id) && !is_slot_held(slot)) {
            clear_slot(slot);
        }
    }
}

void HaoLink_DeviceReceive(hao_link_device_t *device, uint8_t link_id, const uint8_t *data, size_t len,
                           uint32_t now_ms)
{
    if ((link_id >= HAO_LINK_MAX_LINKS) || !device->links[link_id].is_open) {
        return;
    }
    device->now_ms = now_ms;
    device->current_link_id = link_id;
    HaoLink_ReceiverFeed(&device->links[link_id].receiver, data, len, now_ms, handle_frame, device);
}

static void send_link_lost(hao_link_device_t *device, uint8_t host_address)
{
    uint8_t payload[FAULT_LINK_LOST_LEN];

    HaoLink_PutU16(&payload[HAO_LINK_FAULT_EVT_FAULT_CODE_OFFSET], HAO_LINK_FAULT_CODE_LINK_LOST);
    payload[HAO_LINK_FAULT_EVT_IS_ACTIVE_OFFSET] = 1U;
    payload[HAO_LINK_FAULT_EVT_DETAIL_OFFSET] = host_address;
    (void)HaoLink_DeviceSendEvent(device, HAO_LINK_MSG_FAULT, payload, sizeof(payload));
}

void HaoLink_DeviceTick(hao_link_device_t *device, uint32_t now_ms)
{
    size_t i;

    device->now_ms = now_ms;
    for (i = 0U; i < HAO_LINK_MAX_LINKS; i++) {
        if (device->links[i].is_open) {
            HaoLink_ReceiverTick(&device->links[i].receiver, now_ms);
        }
    }
    for (i = 0U; i < HAO_LINK_HOST_SLOTS; i++) {
        hao_link_host_slot_t *slot = &device->slots[i];

        if (!slot->is_used) {
            continue;
        }
        if (slot->is_watchdog_armed && has_passed(now_ms, slot->watchdog_fed_ms, slot->watchdog_timeout_ms)) {
            /* Part 2 §5.3 rule 4: safe state first, then tell every host which one was lost. */
            slot->is_watchdog_armed = false;
            device->config.stop_all(device->config.context);
            send_link_lost(device, slot->address);
        }
        if (!device->links[slot->link_id].is_open && !is_slot_held(slot)) {
            clear_slot(slot);
        }
    }
}

static bool queue_bus_event(hao_link_device_t *device, uint8_t link_id, const hao_link_header_t *header,
                            const uint8_t *payload, size_t len)
{
    hao_link_bus_event_t *event;

    if ((device->bus_event_count >= HAO_LINK_BUS_EVENT_QUEUE) || (len > HAO_LINK_BUS_EVENT_PAYLOAD_MAX)) {
        return false;
    }
    event = &device->bus_events[device->bus_event_count];
    event->link_id = link_id;
    event->msg_id = header->msg_id;
    event->txn = header->txn;
    event->payload_len = (uint16_t)len;
    if (len > 0U) {
        memcpy(event->payload, payload, len);
    }
    device->bus_event_count++;
    return true;
}

bool HaoLink_DeviceSendEvent(hao_link_device_t *device, uint16_t msg_id, const uint8_t *payload, size_t len)
{
    hao_link_header_t header;
    bool is_sent_everywhere = true;
    size_t i;

    fill_event_header(device, msg_id, device->event_counter, &header);
    device->event_counter++;
    if (len > HAO_LINK_MAX_PAYLOAD) {
        device->dropped_events++;
        return false;
    }
    for (i = 0U; i < HAO_LINK_MAX_LINKS; i++) {
        const hao_link_link_t *link = &device->links[i];

        if (!link->is_open) {
            continue;
        }
        if (link->is_shared_bus) {
            if (!queue_bus_event(device, (uint8_t)i, &header, payload, len)) {
                is_sent_everywhere = false;
            }
        } else if (!send_frame(device, (uint8_t)i, &header, payload, len)) {
            is_sent_everywhere = false;
        }
    }
    if (!is_sent_everywhere) {
        device->dropped_events++;
    }
    return is_sent_everywhere;
}

bool HaoLink_DeviceFinishJob(hao_link_device_t *device, const hao_link_job_t *job, uint8_t status,
                             const uint8_t *result, size_t result_len)
{
    uint8_t payload[JOB_DONE_FIXED_LEN + HAO_LINK_JOB_RESULT_MAX];
    hao_link_host_slot_t *slot;
    bool is_stored = false;

    if ((job == NULL) || (result_len > HAO_LINK_JOB_RESULT_MAX) || (job->slot_index >= HAO_LINK_HOST_SLOTS)) {
        return false;
    }
    slot = &device->slots[job->slot_index];
    if (slot->is_used && (slot->generation == job->slot_generation) && (slot->job_state == HAO_LINK_JOB_RUNNING) &&
        (slot->job_msg_id == job->msg_id) && (slot->job_txn == job->txn)) {
        slot->job_state = HAO_LINK_JOB_DONE;
        slot->job_status = status;
        slot->job_result_len = (uint16_t)result_len;
        slot->job_ended_ms = device->now_ms;
        if (result_len > 0U) {
            memcpy(slot->job_result, result, result_len);
        }
        is_stored = true;
    }
    HaoLink_PutU16(&payload[HAO_LINK_JOB_DONE_EVT_REQUEST_MSG_ID_OFFSET], job->msg_id);
    HaoLink_PutU16(&payload[HAO_LINK_JOB_DONE_EVT_REQUEST_TXN_OFFSET], job->txn);
    payload[HAO_LINK_JOB_DONE_EVT_STATUS_OFFSET] = status;
    if (result_len > 0U) {
        memcpy(&payload[HAO_LINK_JOB_DONE_EVT_RESULT_OFFSET], result, result_len);
    }
    (void)HaoLink_DeviceSendEvent(device, HAO_LINK_MSG_JOB_DONE, payload, JOB_DONE_FIXED_LEN + result_len);
    return is_stored;
}

void HaoLink_DeviceCountOverflow(hao_link_device_t *device, uint32_t lost_bytes)
{
    device->rx_overflows += lost_bytes;
}
