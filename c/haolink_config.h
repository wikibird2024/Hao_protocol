#ifndef HAOLINK_CONFIG_H
#define HAOLINK_CONFIG_H

/* Compile-time limits of the HaoLink device library. A project overrides any of them with -D or by
   defining them before this header is included. All RAM is static: no malloc. */

/* Largest payload this device accepts (GetInfo.max_payload). Part 1 §12: at least 128. */
#ifndef HAO_LINK_MAX_PAYLOAD
#define HAO_LINK_MAX_PAYLOAD 256U
#endif

/* Hosts served at the same time (Part 1 §9.4 rule 6): at least 2. */
#ifndef HAO_LINK_HOST_SLOTS
#define HAO_LINK_HOST_SLOTS 4U
#endif

/* Links open at the same time (UART, USB, one BLE connection, ...), numbered 0 .. HAO_LINK_MAX_LINKS-1. */
#ifndef HAO_LINK_MAX_LINKS
#define HAO_LINK_MAX_LINKS 4U
#endif

/* Largest response payload of a repeat-unsafe request; it is kept in the reply cache (Part 1 §9.4). */
#ifndef HAO_LINK_CACHED_RESPONSE_MAX
#define HAO_LINK_CACHED_RESPONSE_MAX 32U
#endif

/* Largest JobDone result kept in the "last job" entry (Part 1 §9.4, Part 2 §7.3). */
#ifndef HAO_LINK_JOB_RESULT_MAX
#define HAO_LINK_JOB_RESULT_MAX 32U
#endif

/* Events waiting for a turn on shared-bus links (RS-485 multi-drop, Part 1 §11): one entry per event
   and bus link. A device sends them only right after one of its own responses on that bus. */
#ifndef HAO_LINK_BUS_EVENT_QUEUE
#define HAO_LINK_BUS_EVENT_QUEUE 4U
#endif

/* Largest event payload that can wait in that queue: JobDone with a full result by default. */
#ifndef HAO_LINK_BUS_EVENT_PAYLOAD_MAX
#define HAO_LINK_BUS_EVENT_PAYLOAD_MAX (HAO_LINK_JOB_RESULT_MAX + 5U)
#endif

#if HAO_LINK_MAX_PAYLOAD < 128U || HAO_LINK_MAX_PAYLOAD > 65535U
#error "HAO_LINK_MAX_PAYLOAD must be 128 .. 65535 (Part 1 §12)"
#endif
#if HAO_LINK_HOST_SLOTS < 2U || HAO_LINK_HOST_SLOTS > 255U
#error "HAO_LINK_HOST_SLOTS must be 2 .. 255 (Part 1 §9.4 rule 6)"
#endif
#if HAO_LINK_MAX_LINKS < 1U || HAO_LINK_MAX_LINKS > 255U
#error "HAO_LINK_MAX_LINKS must be 1 .. 255"
#endif
#if HAO_LINK_CACHED_RESPONSE_MAX > HAO_LINK_MAX_PAYLOAD
#error "HAO_LINK_CACHED_RESPONSE_MAX must not be larger than HAO_LINK_MAX_PAYLOAD"
#endif
#if HAO_LINK_JOB_RESULT_MAX + 5U > HAO_LINK_MAX_PAYLOAD
#error "HAO_LINK_JOB_RESULT_MAX + 5 must fit in HAO_LINK_MAX_PAYLOAD (JobDone payload)"
#endif

#if HAO_LINK_BUS_EVENT_QUEUE < 1U || HAO_LINK_BUS_EVENT_QUEUE > 255U
#error "HAO_LINK_BUS_EVENT_QUEUE must be 1 .. 255"
#endif
#if HAO_LINK_BUS_EVENT_PAYLOAD_MAX < 4U || HAO_LINK_BUS_EVENT_PAYLOAD_MAX > HAO_LINK_MAX_PAYLOAD
#error "HAO_LINK_BUS_EVENT_PAYLOAD_MAX must be 4 (Fault link_lost) .. HAO_LINK_MAX_PAYLOAD"
#endif

#endif /* HAOLINK_CONFIG_H */
