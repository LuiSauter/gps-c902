//! `fleet-server`: the single binary of the fleet platform (`docs/plan.md` §4, D12).
//!
//! | Module | Role |
//! |--------|------|
//! | [`config`] | `FLEET_*` and `ADMIN_*` environment variables (`docs/config.md`) |
//! | [`envfile`] | optional `.env` in the working directory, loaded at startup |
//! | [`serve`] | `serve`: wires everything and shuts it down gracefully |
//! | [`pipeline`] | gateway events → raw packets, device state; one task per device |
//! | [`processor`] | decoding path shared with `reprocess`: positions, status, rules, events |
//! | [`events`] | insert (de-duplicated) → live `event` → browser push |
//! | [`dispatcher`] | command delivery ([`api::CommandBus`]) |
//! | [`directory`] | registered-device cache (gateway allowlist) |
//! | [`geocode`] | reverse geocoding with cache and rate limit |
//! | [`metrics`] | `/metrics` in Prometheus text format |
//! | [`jobs`] | command expiry, raw packet retention, session cleanup |
//! | [`reprocess`] | `reprocess`: replay raw packets |
//! | [`admin`] | first operator and `create-user` |
#![warn(missing_docs)]

pub mod admin;
pub mod config;
pub mod directory;
pub mod dispatcher;
pub mod envfile;
pub mod events;
pub mod geocode;
pub mod jobs;
pub mod metrics;
pub mod pipeline;
pub mod processor;
pub mod reprocess;
pub mod serve;

pub use config::{Config, ConfigError, Timing};
pub use serve::{Running, start};
