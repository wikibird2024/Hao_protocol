# HaoLink Specification — Open Issues

Proposed changes that are not decided yet. None of them changes a byte of the frame.
When an issue is accepted, it moves into the parts and gets a row in `docs/decisions.md`.
Ids are never reused.

**Open now:** none.

| Id | Title | Status | Now in | Idea from |
|---|---|---|---|---|
| OI-1 | Timeout and reply-cache lifetime per link | ✅ Accepted in 0.4 | Part 1 §9.3, §11.1 | CoAP (RFC 7252) |
| OI-2 | Cache only repeat-unsafe messages | ✅ Accepted in 0.4 | Part 1 §9.4, Part 2 §4, Part 3 rule 2.9 | CoAP / LWIG |
| OI-3 | Guideline for streaming sensor data | ✅ Accepted in 0.4 | Part 2 §9 | SenML (RFC 8428) |
| OI-4 | Log text and frames on one UART | ✅ Accepted in 0.4 | Part 1 §11.2 | Pigweed pw_hdlc |
