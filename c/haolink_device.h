#ifndef HAOLINK_DEVICE_H
#define HAOLINK_DEVICE_H

/* HaoLink device side (Part 1 §5, §9, §10; Part 2 §5): links, host slots, reply cache, long jobs,
   one link watchdog per host, events, and the core messages Ping, GetInfo, Heartbeat, GetStats, StopAll.
   Every other request (Reset, ParamGet/Set, Upgrade*, module and project messages) goes to the
   project's request handler.

   Threads: call every HaoLink_Device* function from one task or loop only. An ISR puts received bytes
   in the port's own ring buffer; the task passes them to HaoLink_DeviceReceive. */

#include "haolink_config.h"
#include "haolink_core_messages.h"
#include "haolink_frame.h"

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define HAO_LINK_GET_INFO_UID_SIZE 12U
#define HAO_LINK_JOB_KEEP_MS 60000U /* "last job" entry kept after the job ends (Part 1 §9.4) */

/* Timing class of a link (Part 1 §11.1). */
typedef enum {
    HAO_LINK_LINK_WIRED = 0,   /* UART, RS-485, USB: cache 2 s, byte timeout 100 ms */
    HAO_LINK_LINK_NETWORK = 1, /* TCP, UDP, MQTT, BLE: cache 10 s, byte timeout 1 s */
    HAO_LINK_LINK_SHARED_BUS = 2, /* RS-485 multi-drop: WIRED timing; events wait for this device's turn */
} hao_link_link_class_t;

/* One row per message: build a table from a generated list with HAO_LINK_MESSAGE_INFO_ROW. */
typedef struct {
    uint16_t msg_id;
    bool is_event;
    bool is_broadcast_ok;
    bool is_repeat_safe;
    uint16_t min_len; /* shortest request payload */
} hao_link_message_info_t;

/* static const hao_link_message_info_t s_messages[] = { DEMO_MESSAGE_LIST(HAO_LINK_MESSAGE_INFO_ROW) }; */
#define HAO_LINK_MESSAGE_INFO_ROW(NAME, ID, IS_EVENT, IS_BROADCAST_OK, IS_REPEAT_SAFE, MIN_LEN) \
    {(ID), (IS_EVENT) != 0, (IS_BROADCAST_OK) != 0, (IS_REPEAT_SAFE) != 0, (MIN_LEN)},

/* Names a running long job, for HaoLink_DeviceFinishJob. */
typedef struct {
    uint8_t slot_index;
    uint16_t slot_generation;
    uint16_t msg_id;
    uint16_t txn;
} hao_link_job_t;

/* A request passed to the project's handler. */
typedef struct {
    uint8_t link_id;
    uint8_t host_address; /* the request's src */
    uint16_t msg_id;
    uint16_t txn;
    const uint8_t *payload;
    uint16_t payload_len;
    bool is_broadcast;
    bool is_no_reply;      /* no response will be sent, whatever the handler returns */
    bool is_job_running;   /* this host already has a running job: answer busy, never accepted (§9.5 rule 4) */
    hao_link_job_t job;    /* use it with HaoLink_DeviceFinishJob when answering accepted */
} hao_link_request_t;

/* Where the handler writes the response payload. */
typedef struct {
    uint8_t *payload;
    uint16_t payload_size; /* room in payload; smaller for repeat-unsafe requests (cached) */
    uint16_t payload_len;  /* set by the handler */
} hao_link_reply_t;

/* Writes one whole frame on a link, in one piece (Part 1 §11.2). false: it could not be queued. */
typedef bool (*hao_link_send_fn)(void *context, uint8_t link_id, const uint8_t *frame, size_t frame_len);

/* Brings every output to its safe state (Part 2 §5.6). Must not block; may be called again at any time. */
typedef void (*hao_link_stop_all_fn)(void *context);

/* Runs a request the library does not handle itself. Returns the status code (Part 1 §6). A Reset
   handler answers ok and resets only after it returns, so the response goes out first (Part 2 §5.5).
   Every job answered accepted MUST end with HaoLink_DeviceFinishJob, also when StopAll stops it
   (status failed): a running job holds its host slot. Call it from the main loop, not from stop_all. */
typedef uint8_t (*hao_link_request_fn)(void *context, const hao_link_request_t *request, hao_link_reply_t *reply);

typedef struct {
    uint8_t address; /* 0x01 .. 0xDF */
    uint8_t fw_major;
    uint8_t fw_minor;
    uint8_t fw_patch;
    uint16_t device_type;
    uint32_t schema_crc;
    uint8_t uid[HAO_LINK_GET_INFO_UID_SIZE];
    const char *name; /* board name for GetInfo, at most 255 bytes */
    const hao_link_message_info_t *project_messages; /* module and project messages; may be NULL */
    size_t project_message_count;
    hao_link_send_fn send;               /* required */
    hao_link_stop_all_fn stop_all;       /* required */
    hao_link_request_fn handle_request;  /* NULL: every other request answers unknown_msg */
    void *context;                       /* passed to the three functions above */
} hao_link_device_config_t;

typedef enum {
    HAO_LINK_JOB_NONE = 0,
    HAO_LINK_JOB_RUNNING = 1,
    HAO_LINK_JOB_DONE = 2,
} hao_link_job_state_t;

/* What the device keeps for one host: a link and an address (Part 1 §9.4). */
typedef struct {
    bool is_used;
    uint8_t link_id;
    uint8_t address;
    uint16_t generation; /* changes each time the slot is cleared, so an old job handle cannot match */
    uint32_t last_used_ms;

    bool is_watchdog_armed;
    uint16_t watchdog_timeout_ms;
    uint32_t watchdog_fed_ms;

    bool has_last_response;
    uint16_t last_response_msg_id;
    uint16_t last_response_txn;
    uint8_t last_response_status;
    uint16_t last_response_len;
    uint32_t last_response_sent_ms;
    uint8_t last_response_payload[HAO_LINK_CACHED_RESPONSE_MAX];

    hao_link_job_state_t job_state;
    uint16_t job_msg_id;
    uint16_t job_txn;
    uint8_t job_status;
    uint16_t job_result_len;
    uint32_t job_ended_ms;
    uint8_t job_result[HAO_LINK_JOB_RESULT_MAX];
} hao_link_host_slot_t;

/* An event waiting for its turn on one shared-bus link (Part 1 §11). */
typedef struct {
    uint8_t link_id;
    uint16_t msg_id;
    uint16_t txn; /* the event counter when it was raised, so every link sees the same txn */
    uint16_t payload_len;
    uint8_t payload[HAO_LINK_BUS_EVENT_PAYLOAD_MAX];
} hao_link_bus_event_t;

typedef struct {
    bool is_open;
    bool is_shared_bus;
    uint32_t reply_cache_lifetime_ms;
    hao_link_receiver_t receiver;
    uint8_t receive_buffer[HAO_LINK_MAX_PAYLOAD + HAO_LINK_FRAME_OVERHEAD];
} hao_link_link_t;

typedef struct {
    hao_link_device_config_t config;
    hao_link_link_t links[HAO_LINK_MAX_LINKS];
    hao_link_host_slot_t slots[HAO_LINK_HOST_SLOTS];
    uint16_t event_counter;
    uint32_t now_ms;
    uint8_t current_link_id; /* link of the frame being handled */
    hao_link_bus_event_t bus_events[HAO_LINK_BUS_EVENT_QUEUE]; /* oldest first */
    size_t bus_event_count;

    uint32_t rx_frames;
    uint32_t tx_frames;
    uint32_t rx_bad_frames_device; /* rejected after the receiver: bad src, reserved bits */
    uint32_t rx_overflows;
    uint32_t dropped_events;

    uint8_t reply_payload[HAO_LINK_MAX_PAYLOAD];
    uint8_t send_buffer[HAO_LINK_MAX_PAYLOAD + HAO_LINK_FRAME_OVERHEAD];
} hao_link_device_t;

/* Sets up the device; all links start closed. false: a required function is missing, the address is
   not a device address, or the name does not fit in GetInfo. */
bool HaoLink_DeviceInit(hao_link_device_t *device, const hao_link_device_config_t *config);

/* Opens a link (UART at start-up, a TCP connect, BLE notifications turned on). */
bool HaoLink_DeviceOpenLink(hao_link_device_t *device, uint8_t link_id, hao_link_link_class_t link_class);

/* Closes a link. Events waiting for it are dropped. Host slots on it without an armed watchdog or a running job are cleared; an armed
   watchdog keeps running, so a host that disconnects while in control still stops the device. */
void HaoLink_DeviceCloseLink(hao_link_device_t *device, uint8_t link_id);

/* Passes bytes received on a link at now_ms. Bytes on a closed link are ignored. */
void HaoLink_DeviceReceive(hao_link_device_t *device, uint8_t link_id, const uint8_t *data, size_t len,
                           uint32_t now_ms);

/* Runs the watchdogs, byte timeouts and cache expiry. Call it often (every 10 ms or faster): the
   watchdog fires at most one tick late. */
void HaoLink_DeviceTick(hao_link_device_t *device, uint32_t now_ms);

/* Sends an event on every open link (Part 1 §10). The event counter goes up even when sending fails,
   so the host sees the gap. On a shared-bus link the event waits in a queue and goes out right after
   this device's next response there (Part 1 §11). false: not sent or not queued on at least one open
   link (counted once in dropped_events): send failed, queue full, or payload longer than
   HAO_LINK_BUS_EVENT_PAYLOAD_MAX for a shared bus. */
bool HaoLink_DeviceSendEvent(hao_link_device_t *device, uint16_t msg_id, const uint8_t *payload, size_t len);

/* Ends a job that was answered accepted: stores the final status and result for retries, then sends
   JobDone on every open link. false: the result is longer than HAO_LINK_JOB_RESULT_MAX (nothing is
   sent), or the host's slot was cleared meanwhile (JobDone is still sent, nothing is stored). */
bool HaoLink_DeviceFinishJob(hao_link_device_t *device, const hao_link_job_t *job, uint8_t status,
                             const uint8_t *result, size_t result_len);

/* Counts bytes the port lost because its receive buffer was full (GetStats rx_overflows). */
void HaoLink_DeviceCountOverflow(hao_link_device_t *device, uint32_t lost_bytes);

#endif /* HAOLINK_DEVICE_H */
