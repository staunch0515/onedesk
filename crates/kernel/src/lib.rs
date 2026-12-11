//! OneDesk kernel (kernel-design §3–§5, §7.4–7.5, §9, §12). No Tauri, no interface text, and no
//! knowledge of any particular plugin: it knows resources, plugins and views.
// Stage 4 §16: a build with fewer modules leaves helpers that only those modules use.
#![cfg_attr(not(feature = "desktop"), allow(dead_code, unused_imports, unused_variables, unused_mut))]

pub mod blobs;
#[cfg(feature = "plugin-dev")]
pub mod coderun;
#[cfg(feature = "plugin-dev")]
pub mod pluginbuild;
mod calls;
#[cfg(feature = "network")]
mod carry;
pub mod datafile;
mod commands;
pub mod deps;
mod install_requests;
mod time_budget;
pub mod events;
pub mod process;
pub mod files;
mod host;
mod i18n;
pub mod kernel;
mod kind_children;
#[cfg(feature = "mcp")]
pub mod ai_tools;
pub mod workspace_settings;
pub mod manifest;
mod pages;
mod reach;
#[cfg(feature = "packages")]
pub mod packages;
pub mod pack_links;
mod runcall;
pub mod params;
pub mod stamps;
mod audit_query;
mod dispatch;
mod env_params;
mod history;
mod resource_meta;
mod search;
mod trash;
mod workspace_config;
mod artifacts;
mod assist;
mod interfaces;
mod result_actions;
mod runs;
mod computed_trees;
pub mod copies;
mod page_events;
mod palette;
mod plugin_settings;
mod subtree;
#[cfg(feature = "network")]
pub mod network;
#[cfg(feature = "network")]
pub mod tls;
#[cfg(feature = "network")]
mod ext_session;
pub mod secrets;
mod versions;
pub mod apply;
pub mod share_rebuild;
pub mod conflicts;
pub mod digest;
pub mod journal;
pub mod members;
pub mod order_key;
pub mod units;
pub mod mcp_params;
pub mod pipeline;
pub mod retention;
pub mod platform;
mod plugin_dirs;
pub mod identity;
pub mod locks;
pub mod person;
pub mod algorithms;
mod person_rpc;
#[cfg(feature = "letters")]
pub mod letters;
#[cfg(feature = "letters")]
mod filing;
#[cfg(feature = "letters")]
pub mod originals;
#[cfg(feature = "letters")]
mod readable_letters;
#[cfg(feature = "letters")]
pub mod evidence;
#[cfg(feature = "letters")]
mod snapshot_read;
#[cfg(feature = "letters")]
mod proposal_mail;
#[cfg(feature = "letters")]
mod push;
#[cfg(feature = "letters")]
pub mod strangers;
#[cfg(feature = "letters")]
pub mod ballots;
#[cfg(feature = "listing")]
mod listing;
pub mod policy;
pub mod proposals;
pub mod publishers;
pub mod refs;
pub mod sandbox;
pub mod store;
pub mod sync_classes;
pub mod wakes;
#[cfg(feature = "sync")]
pub mod sync;
#[cfg(feature = "post")]
pub mod post;
mod embed;
mod ref_queries;
#[cfg(feature = "transfer")]
mod run_export;
#[cfg(feature = "transfer")]
pub mod workspace_transfer;
pub mod transport;
pub mod util;
pub mod workspace;

pub use kernel::{HostPolicy, Kernel, KernelConfig, Opener, DEFAULT_PLUGIN_IDLE};
pub use sandbox::SandboxConfig;
