//! Zeno's backend. Every module is in one of these folders; a folder may use only the ones above it
//! (rule `backend-folders` in `scripts/check-guardrails.mjs`).

pub mod base;
pub mod data;
pub mod knowledge;
pub mod channels;
pub mod engines;
pub mod work;
pub mod learning;
pub mod setup;
pub mod migrations;
pub mod ask;
pub mod intake;
pub mod tools;
pub mod server;
