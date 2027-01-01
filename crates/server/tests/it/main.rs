//! The integration tests of the server, one program (#327): each file
//! directly in `tests/` would link the whole crate once more.

mod cli;
mod common;
mod http;
mod http_addresses;
mod http_alarms;
mod http_carry;
mod http_channel;
mod http_leader;
mod http_lipsync;
mod http_locks;
mod http_machine;
mod http_maychange;
mod http_ports;
mod http_readiness;
mod http_rigtest;
mod scene_stuck;
mod vswitcher;
