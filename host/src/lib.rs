//! HaoLink host library (Part 1 and Part 2 of the spec). Written from the spec, not from the C board
//! library, so the two check each other through the shared vectors.

pub mod capture;
pub mod conformance;
pub mod frame;
pub mod host;
pub mod link;
pub mod messages;
pub mod upgrade;
