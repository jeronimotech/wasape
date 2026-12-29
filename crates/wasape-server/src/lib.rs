//! wasape server: multi-tenant REST API, webhook outbox and the clients
//! behind them.

pub mod accounts;
pub mod agents;
pub mod alerts;
pub mod api;
pub mod appstate;
pub mod billing;
pub mod calls;
pub mod db;
pub mod dev;
pub mod drafts;
pub mod governor;
pub mod history;
pub mod import;
pub mod instances;
pub mod mail;
pub mod media;
pub mod net;
pub mod nodes;
pub mod pictures;
pub mod queue;
pub mod vault;
pub mod webhooks;
