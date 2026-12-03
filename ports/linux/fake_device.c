/* HaoLink fake device for Linux: the C board library behind a TCP port, one connection per link.
   It lets the PC tools run end to end without a board, and can damage bytes on purpose.

     ./build/fake_device [--port 7720] [--drop PER_MILLE] [--flip PER_MILLE] [--seed N]
                         [--link network|wired|bus] [--chunk BYTES] [--delay-ms MS]

   Link profiles, to try a link's shape before the board exists: --link sets the timing class of every
   connection (bus = RS-485 multi-drop: events wait for a poll), --chunk sends each frame in pieces
   (20 = smallest BLE notification), --delay-ms waits before each frame (a slow radio).

   Project part (for tests only): parameters 0x0001 blink_period_ms (u32), 0x0002 wifi_name (str),
   0x0003 wifi_password (str, write-only), 0x0004 board_temp_c (i16, read-only); message 0x1000 Wait
   (u32 duration_ms, a long job); firmware upgrade into RAM. "Safe state" is a line on stdout. */

#include "haolink_device.h"

#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

#define NS_PER_MS 1000000L
#define PIECE_GAP_MS 1U

#define DEFAULT_PORT 7720U
#define DEVICE_ADDRESS 0x01U
#define POLL_PERIOD_MS 5
#define READ_CHUNK 512U
#define PER_MILLE 1000U
#define MSG_WAIT 0x1000U
#define PARAM_BLINK_PERIOD_MS 0x0001U
#define PARAM_WIFI_NAME 0x0002U
#define PARAM_WIFI_PASSWORD 0x0003U
#define PARAM_BOARD_TEMP_C 0x0004U
#define WIFI_TEXT_MAX 32U
#define IMAGE_MAX (64U * 1024U)
#define UPGRADE_CHUNK_MAX 192U
#define NO_SOCKET (-1)

typedef struct {
    uint32_t drop_per_mille;
    uint32_t flip_per_mille;
    uint32_t seed;
} fault_settings_t;

typedef struct {
    hao_link_link_class_t link_class;
    size_t chunk_bytes; /* 0: whole frame in one write */
    uint32_t delay_ms;
} link_profile_t;

static hao_link_device_t s_device;
static int s_sockets[HAO_LINK_MAX_LINKS];
static fault_settings_t s_faults;
static link_profile_t s_profile = {HAO_LINK_LINK_NETWORK, 0U, 0U};
static uint32_t s_blink_period_ms = 500U;
static char s_wifi_name[WIFI_TEXT_MAX + 1U] = "hao-lab";
static char s_wifi_password[WIFI_TEXT_MAX + 1U];
static uint8_t s_image[IMAGE_MAX];
static uint32_t s_image_size;
static uint32_t s_image_crc;
static uint32_t s_image_next_offset;
static bool s_is_upgrading;
static bool s_has_wait_job;
static bool s_is_wait_stopped; /* set by StopAll; the main loop then ends the job as failed */
static hao_link_job_t s_wait_job;
static uint32_t s_wait_end_ms;

static const hao_link_message_info_t s_project_messages[] = {
    {MSG_WAIT, false, false, true, 4U},
};

static uint32_t now_ms(void)
{
    struct timespec time_now;

    clock_gettime(CLOCK_MONOTONIC, &time_now);
    return (uint32_t)((uint64_t)time_now.tv_sec * 1000U + (uint64_t)time_now.tv_nsec / 1000000U);
}

static uint32_t next_random(void)
{
    s_faults.seed = (s_faults.seed * 1103515245U) + 12345U;
    return (s_faults.seed >> 16) % PER_MILLE;
}

/* Drops or flips bytes in place; returns the new length. */
static size_t damage_bytes(uint8_t *bytes, size_t len)
{
    size_t kept = 0U;
    size_t i;

    for (i = 0U; i < len; i++) {
        uint8_t byte = bytes[i];

        if (next_random() < s_faults.drop_per_mille) {
            continue;
        }
        if (next_random() < s_faults.flip_per_mille) {
            byte = (uint8_t)(byte ^ (1U << (next_random() % 8U)));
        }
        bytes[kept] = byte;
        kept++;
    }
    return kept;
}

static void sleep_ms(uint32_t duration_ms)
{
    struct timespec wait;

    wait.tv_sec = (time_t)(duration_ms / 1000U);
    wait.tv_nsec = (long)(duration_ms % 1000U) * NS_PER_MS;
    (void)nanosleep(&wait, NULL);
}

static bool send_on_socket(void *context, uint8_t link_id, const uint8_t *frame, size_t frame_len)
{
    static uint8_t copy[HAO_LINK_MAX_PAYLOAD + HAO_LINK_FRAME_OVERHEAD];
    size_t len;
    size_t sent;
    size_t piece;

    (void)context;
    if (s_sockets[link_id] == NO_SOCKET) {
        return false;
    }
    memcpy(copy, frame, frame_len);
    len = damage_bytes(copy, frame_len);
    if (s_profile.delay_ms > 0U) {
        sleep_ms(s_profile.delay_ms);
    }
    if (s_profile.chunk_bytes == 0U) {
        return send(s_sockets[link_id], copy, len, MSG_NOSIGNAL) == (ssize_t)len;
    }
    for (sent = 0U; sent < len; sent += piece) {
        piece = ((len - sent) < s_profile.chunk_bytes) ? (len - sent) : s_profile.chunk_bytes;
        if (send(s_sockets[link_id], &copy[sent], piece, MSG_NOSIGNAL) != (ssize_t)piece) {
            return false;
        }
        sleep_ms(PIECE_GAP_MS); /* separate pieces, as notifications arrive one by one */
    }
    return true;
}

static void go_to_safe_state(void *context)
{
    (void)context;
    if (s_has_wait_job) {
        s_is_wait_stopped = true;
    }
    printf("[device] SAFE STATE (StopAll)\n");
    fflush(stdout);
}

static uint8_t get_param(uint16_t param_id, hao_link_reply_t *reply)
{
    uint8_t *value = &reply->payload[HAO_LINK_PARAM_GET_RSP_VALUE_OFFSET];
    size_t len;

    HaoLink_PutU16(&reply->payload[HAO_LINK_PARAM_GET_RSP_PARAM_ID_OFFSET], param_id);
    switch (param_id) {
    case PARAM_BLINK_PERIOD_MS:
        reply->payload[HAO_LINK_PARAM_GET_RSP_TYPE_OFFSET] = HAO_LINK_PARAM_TYPE_U32;
        HaoLink_PutU32(value, s_blink_period_ms);
        reply->payload_len = HAO_LINK_PARAM_GET_RSP_MIN_LEN + 4U;
        return HAO_LINK_STATUS_OK;
    case PARAM_WIFI_NAME:
        len = strlen(s_wifi_name);
        reply->payload[HAO_LINK_PARAM_GET_RSP_TYPE_OFFSET] = HAO_LINK_PARAM_TYPE_STR;
        value[0] = (uint8_t)len;
        memcpy(&value[1], s_wifi_name, len);
        reply->payload_len = (uint16_t)(HAO_LINK_PARAM_GET_RSP_MIN_LEN + 1U + len);
        return HAO_LINK_STATUS_OK;
    case PARAM_WIFI_PASSWORD:
        reply->payload_len = 0U;
        return HAO_LINK_STATUS_NOT_ALLOWED; /* write-only (Part 2 §6.4) */
    case PARAM_BOARD_TEMP_C:
        reply->payload[HAO_LINK_PARAM_GET_RSP_TYPE_OFFSET] = HAO_LINK_PARAM_TYPE_I16;
        HaoLink_PutU16(value, (uint16_t)(int16_t)31);
        reply->payload_len = HAO_LINK_PARAM_GET_RSP_MIN_LEN + 2U;
        return HAO_LINK_STATUS_OK;
    default:
        reply->payload_len = 0U;
        return HAO_LINK_STATUS_BAD_PARAM;
    }
}

/* Reads a str value (u8 length + bytes) that must fill the rest of the payload. */
static bool read_text(const uint8_t *value, size_t value_len, char *out, size_t out_size)
{
    size_t text_len;

    if (value_len < 1U) {
        return false;
    }
    text_len = value[0];
    if ((text_len + 1U != value_len) || (text_len >= out_size)) {
        return false;
    }
    memcpy(out, &value[1], text_len);
    out[text_len] = '\0';
    return true;
}

static uint8_t set_param(const hao_link_request_t *request, hao_link_reply_t *reply)
{
    uint16_t param_id = HaoLink_GetU16(&request->payload[HAO_LINK_PARAM_SET_REQ_PARAM_ID_OFFSET]);
    uint8_t type = request->payload[HAO_LINK_PARAM_SET_REQ_TYPE_OFFSET];
    const uint8_t *value = &request->payload[HAO_LINK_PARAM_SET_REQ_VALUE_OFFSET];
    size_t value_len = (size_t)request->payload_len - HAO_LINK_PARAM_SET_REQ_VALUE_OFFSET;

    switch (param_id) {
    case PARAM_BLINK_PERIOD_MS:
        if ((type != HAO_LINK_PARAM_TYPE_U32) || (value_len != 4U) || (HaoLink_GetU32(value) == 0U)) {
            return HAO_LINK_STATUS_BAD_PARAM;
        }
        s_blink_period_ms = HaoLink_GetU32(value);
        break;
    case PARAM_WIFI_NAME:
        if ((type != HAO_LINK_PARAM_TYPE_STR) || !read_text(value, value_len, s_wifi_name, sizeof(s_wifi_name))) {
            return HAO_LINK_STATUS_BAD_PARAM;
        }
        break;
    case PARAM_WIFI_PASSWORD:
        if ((type != HAO_LINK_PARAM_TYPE_STR) ||
            !read_text(value, value_len, s_wifi_password, sizeof(s_wifi_password))) {
            return HAO_LINK_STATUS_BAD_PARAM;
        }
        HaoLink_PutU16(reply->payload, param_id);
        reply->payload[HAO_LINK_PARAM_SET_RSP_TYPE_OFFSET] = type;
        reply->payload_len = HAO_LINK_PARAM_SET_RSP_MIN_LEN; /* empty value: never sent back */
        return HAO_LINK_STATUS_OK;
    case PARAM_BOARD_TEMP_C:
        return HAO_LINK_STATUS_NOT_ALLOWED; /* read-only */
    default:
        return HAO_LINK_STATUS_BAD_PARAM;
    }
    return get_param(param_id, reply);
}

static uint8_t upgrade(const hao_link_request_t *request, hao_link_reply_t *reply)
{
    const uint8_t *payload = request->payload;

    switch (request->msg_id) {
    case HAO_LINK_MSG_UPGRADE_BEGIN:
        if ((HaoLink_GetU32(&payload[HAO_LINK_UPGRADE_BEGIN_REQ_IMAGE_SIZE_OFFSET]) > IMAGE_MAX) ||
            (payload[HAO_LINK_UPGRADE_BEGIN_REQ_TARGET_OFFSET] != 0U)) {
            return HAO_LINK_STATUS_BAD_PARAM;
        }
        s_image_size = HaoLink_GetU32(&payload[HAO_LINK_UPGRADE_BEGIN_REQ_IMAGE_SIZE_OFFSET]);
        s_image_crc = HaoLink_GetU32(&payload[HAO_LINK_UPGRADE_BEGIN_REQ_IMAGE_CRC_OFFSET]);
        s_image_next_offset = 0U;
        s_is_upgrading = true;
        HaoLink_PutU16(reply->payload, UPGRADE_CHUNK_MAX);
        reply->payload_len = HAO_LINK_UPGRADE_BEGIN_RSP_MIN_LEN;
        return HAO_LINK_STATUS_OK;
    case HAO_LINK_MSG_UPGRADE_WRITE: {
        uint32_t offset = HaoLink_GetU32(&payload[HAO_LINK_UPGRADE_WRITE_REQ_OFFSET_OFFSET]);
        size_t len = (size_t)request->payload_len - HAO_LINK_UPGRADE_WRITE_REQ_DATA_OFFSET;

        if (!s_is_upgrading) {
            return HAO_LINK_STATUS_NOT_READY;
        }
        if ((offset > s_image_next_offset) || (len > UPGRADE_CHUNK_MAX) || ((offset + len) > s_image_size)) {
            return HAO_LINK_STATUS_BAD_PARAM;
        }
        memcpy(&s_image[offset], &payload[HAO_LINK_UPGRADE_WRITE_REQ_DATA_OFFSET], len);
        if ((offset + len) > s_image_next_offset) {
            s_image_next_offset = (uint32_t)(offset + len);
        }
        HaoLink_PutU32(reply->payload, s_image_next_offset);
        reply->payload_len = HAO_LINK_UPGRADE_WRITE_RSP_MIN_LEN;
        return HAO_LINK_STATUS_OK;
    }
    case HAO_LINK_MSG_UPGRADE_COMMIT:
        if (!s_is_upgrading) {
            return HAO_LINK_STATUS_NOT_READY;
        }
        if ((s_image_next_offset != s_image_size) || (HaoLink_Crc32(0U, s_image, s_image_size) != s_image_crc)) {
            return HAO_LINK_STATUS_FAILED;
        }
        s_is_upgrading = false;
        printf("[device] new image accepted: %lu bytes\n", (unsigned long)s_image_size);
        return HAO_LINK_STATUS_OK;
    default: /* UpgradeAbort */
        s_is_upgrading = false;
        return HAO_LINK_STATUS_OK;
    }
}

static uint8_t handle_request(void *context, const hao_link_request_t *request, hao_link_reply_t *reply)
{
    (void)context;
    switch (request->msg_id) {
    case HAO_LINK_MSG_PARAM_GET:
        return get_param(HaoLink_GetU16(&request->payload[HAO_LINK_PARAM_GET_REQ_PARAM_ID_OFFSET]), reply);
    case HAO_LINK_MSG_PARAM_SET:
        return set_param(request, reply);
    case HAO_LINK_MSG_UPGRADE_BEGIN:
    case HAO_LINK_MSG_UPGRADE_WRITE:
    case HAO_LINK_MSG_UPGRADE_COMMIT:
    case HAO_LINK_MSG_UPGRADE_ABORT:
        return upgrade(request, reply);
    case MSG_WAIT:
        if (request->is_job_running || s_has_wait_job) {
            return HAO_LINK_STATUS_BUSY;
        }
        s_has_wait_job = true;
        s_wait_job = request->job;
        s_wait_end_ms = now_ms() + HaoLink_GetU32(request->payload);
        return HAO_LINK_STATUS_ACCEPTED;
    default:
        return HAO_LINK_STATUS_UNKNOWN_MSG;
    }
}

static int open_server(uint16_t port)
{
    struct sockaddr_in address;
    int yes = 1;
    int server = socket(AF_INET, SOCK_STREAM, 0);

    if (server < 0) {
        return NO_SOCKET;
    }
    setsockopt(server, SOL_SOCKET, SO_REUSEADDR, &yes, sizeof(yes));
    memset(&address, 0, sizeof(address));
    address.sin_family = AF_INET;
    address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    address.sin_port = htons(port);
    if ((bind(server, (struct sockaddr *)&address, sizeof(address)) != 0) || (listen(server, 4) != 0)) {
        close(server);
        return NO_SOCKET;
    }
    return server;
}

static void accept_link(int server)
{
    int client = accept(server, NULL, NULL);
    uint8_t link_id;

    if (client < 0) {
        return;
    }
    for (link_id = 0U; link_id < HAO_LINK_MAX_LINKS; link_id++) {
        if (s_sockets[link_id] == NO_SOCKET) {
            s_sockets[link_id] = client;
            (void)HaoLink_DeviceOpenLink(&s_device, link_id, s_profile.link_class);
            printf("[device] link %u open\n", (unsigned)link_id);
            fflush(stdout);
            return;
        }
    }
    close(client); /* every link is in use */
}

static void read_link(uint8_t link_id)
{
    uint8_t bytes[READ_CHUNK];
    ssize_t got = recv(s_sockets[link_id], bytes, sizeof(bytes), 0);

    if (got <= 0) {
        close(s_sockets[link_id]);
        s_sockets[link_id] = NO_SOCKET;
        HaoLink_DeviceCloseLink(&s_device, link_id);
        printf("[device] link %u closed\n", (unsigned)link_id);
        fflush(stdout);
        return;
    }
    HaoLink_DeviceReceive(&s_device, link_id, bytes, damage_bytes(bytes, (size_t)got), now_ms());
}

static uint32_t parse_number(const char *text)
{
    return (uint32_t)strtoul(text, NULL, 0);
}

int main(int argc, char **argv)
{
    hao_link_device_config_t config;
    uint16_t port = DEFAULT_PORT;
    int server;
    int i;
    const uint8_t boot[] = {HAO_LINK_RESET_REASON_POWER_ON};

    s_faults.seed = 1U;
    for (i = 1; (i + 1) < argc; i += 2) {
        if (strcmp(argv[i], "--port") == 0) {
            port = (uint16_t)parse_number(argv[i + 1]);
        } else if (strcmp(argv[i], "--drop") == 0) {
            s_faults.drop_per_mille = parse_number(argv[i + 1]);
        } else if (strcmp(argv[i], "--flip") == 0) {
            s_faults.flip_per_mille = parse_number(argv[i + 1]);
        } else if (strcmp(argv[i], "--seed") == 0) {
            s_faults.seed = parse_number(argv[i + 1]);
        } else if (strcmp(argv[i], "--chunk") == 0) {
            s_profile.chunk_bytes = parse_number(argv[i + 1]);
        } else if (strcmp(argv[i], "--delay-ms") == 0) {
            s_profile.delay_ms = parse_number(argv[i + 1]);
        } else if (strcmp(argv[i], "--link") == 0) {
            if (strcmp(argv[i + 1], "wired") == 0) {
                s_profile.link_class = HAO_LINK_LINK_WIRED;
            } else if (strcmp(argv[i + 1], "bus") == 0) {
                s_profile.link_class = HAO_LINK_LINK_SHARED_BUS;
            } else {
                s_profile.link_class = HAO_LINK_LINK_NETWORK;
            }
        } else {
            fprintf(stderr, "unknown option %s\n", argv[i]);
            return 1;
        }
    }
    for (i = 0; i < (int)HAO_LINK_MAX_LINKS; i++) {
        s_sockets[i] = NO_SOCKET;
    }
    memset(&config, 0, sizeof(config));
    config.address = DEVICE_ADDRESS;
    config.fw_major = 0U;
    config.fw_minor = 6U;
    config.fw_patch = 0U;
    config.device_type = 0x0001U;
    config.schema_crc = HAO_LINK_SCHEMA_CRC;
    memcpy(config.uid, "fake-device", 11U);
    config.name = "linux-fake-device";
    config.project_messages = s_project_messages;
    config.project_message_count = sizeof(s_project_messages) / sizeof(s_project_messages[0]);
    config.send = send_on_socket;
    config.stop_all = go_to_safe_state;
    config.handle_request = handle_request;
    if (!HaoLink_DeviceInit(&s_device, &config)) {
        fprintf(stderr, "device init failed\n");
        return 1;
    }
    server = open_server(port);
    if (server == NO_SOCKET) {
        fprintf(stderr, "cannot listen on 127.0.0.1:%u: %s\n", (unsigned)port, strerror(errno));
        return 1;
    }
    signal(SIGPIPE, SIG_IGN);
    printf("[device] listening on 127.0.0.1:%u (drop %lu/1000, flip %lu/1000, link class %d, chunk %lu, "
           "delay %lu ms)\n",
           (unsigned)port, (unsigned long)s_faults.drop_per_mille, (unsigned long)s_faults.flip_per_mille,
           (int)s_profile.link_class, (unsigned long)s_profile.chunk_bytes, (unsigned long)s_profile.delay_ms);
    fflush(stdout);
    (void)HaoLink_DeviceSendEvent(&s_device, HAO_LINK_MSG_BOOT, boot, sizeof(boot)); /* no link yet: counted lost */
    for (;;) {
        struct pollfd waits[HAO_LINK_MAX_LINKS + 1U];
        uint8_t link_of_wait[HAO_LINK_MAX_LINKS + 1U];
        nfds_t count = 1U;
        nfds_t wait_index;
        uint8_t link_id;

        waits[0].fd = server;
        waits[0].events = POLLIN;
        for (link_id = 0U; link_id < HAO_LINK_MAX_LINKS; link_id++) {
            if (s_sockets[link_id] != NO_SOCKET) {
                waits[count].fd = s_sockets[link_id];
                waits[count].events = POLLIN;
                link_of_wait[count] = link_id;
                count++;
            }
        }
        if (poll(waits, count, POLL_PERIOD_MS) > 0) {
            if ((waits[0].revents & POLLIN) != 0) {
                accept_link(server);
            }
            for (wait_index = 1U; wait_index < count; wait_index++) {
                if ((waits[wait_index].revents & (POLLIN | POLLHUP | POLLERR)) != 0) {
                    read_link(link_of_wait[wait_index]);
                }
            }
        }
        if (s_has_wait_job && (s_is_wait_stopped || ((int32_t)(now_ms() - s_wait_end_ms) >= 0))) {
            uint8_t status = s_is_wait_stopped ? HAO_LINK_STATUS_FAILED : HAO_LINK_STATUS_OK;

            s_has_wait_job = false;
            s_is_wait_stopped = false;
            (void)HaoLink_DeviceFinishJob(&s_device, &s_wait_job, status, NULL, 0U);
        }
        HaoLink_DeviceTick(&s_device, now_ms());
    }
}
