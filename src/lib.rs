//! turbo-test — native test runner internals (below the user-observable line).
//!
//! Shared substrate used by the milestone spikes and (eventually) the consolidated
//! ModuleRunner. Public surface is deliberately small: plumbing, not framework.

pub mod aes_compat;
pub mod agent;
pub mod async_context;
pub mod async_hooks;
pub mod async_process;
pub mod blocklist;
pub mod brotli_stream;
pub(crate) mod bundle_inputs;
pub mod bundler;
mod ca_certs;
pub mod canon;
mod certain_config;
pub mod ci;
pub mod cli;
pub mod colors;
mod config_text;
pub(crate) mod convex_bridge;
pub mod coverage;
pub mod coverage_branch;
mod coverage_config;
pub mod crypto_compat;
mod data_module;
pub(crate) mod deps_json;
pub mod dns_compat;
#[cfg(feature = "dom-raster")]
mod dom_raster;
mod ec_curves;
mod ed25519_context;
pub mod encrypted_pkcs8;
pub(crate) mod error_stack;
pub mod esbuild_path;
pub mod esm_cjs;
pub mod esm_spy;
pub mod failure;
#[cfg(unix)]
pub mod fs_handles;
mod fs_path;
#[cfg(unix)]
mod fs_waits;
mod fs_watch;
#[cfg(windows)]
pub mod fs_windows;
mod glob_pattern;
pub mod graph;
mod heap_compat;
pub mod heap_guard;
pub mod highlight;
pub mod human;
pub mod idna;
pub mod import_glob;
mod inspect_kinds;
mod io_wait;
mod ipc_codec;
pub mod jos_run;
pub mod key_compat;
pub mod launcher;
mod legacy_addon_bridge;
mod legacy_addon_source;
mod legacy_addon_transport;
mod live_report;
pub mod location;
mod loop_idle;
pub mod mock_read;
pub mod mock_scope;
pub mod napi_host;
pub(crate) mod native_cancellation;
pub(crate) mod native_guard;
pub mod node_compat;
mod node_serdes;
pub mod node_sqlite;
pub mod node_sqlite_aggregate;
pub mod node_sqlite_callbacks;
pub mod node_sqlite_changes;
pub mod node_sqlite_copies;
pub mod node_sqlite_native;
pub mod node_sqlite_statement;
pub mod node_sqlite_table;
mod package_errors;
mod page_url;
pub mod parse_error;
mod plugin_canvas_axe;
pub(crate) mod plugin_deep_ws;
pub(crate) mod plugin_matchers;
mod plugin_mocks;
pub(crate) mod plugin_transforms;
pub mod pnpm_ancestor;
pub mod resolved_config;
pub mod rsa_compat;
mod run_history;
pub mod runner;
pub(crate) mod runtime_sources;
pub mod structured_clone;
mod svgr;
mod tags_config;
mod test_settings;
pub mod text_decoder;
pub mod transform;
pub mod ts_strip;
pub mod ts_strip_host;
pub mod vite_asset;
pub(crate) mod vite_host;
pub(crate) mod vite_modules;
mod vite_watch;
pub mod vm_compat;
pub mod webcrypto_compat;
pub mod whatwg_url;
pub mod zlib_stream;
pub mod zstd_stream;

pub mod message_port;

mod child_spawn;
#[cfg(unix)]
mod child_stdio;
mod platform_constants;
pub mod plugin_reporters;
pub mod process_compat;
mod process_env;
#[cfg(unix)]
mod process_facts;
#[cfg(unix)]
mod process_ids;
pub mod process_usage;
mod reachable;

pub mod http_compat;
pub mod vue;
pub mod x509_compat;

pub(crate) mod host_lookup;
pub(crate) mod network_interfaces;
pub(crate) mod ready_order;
mod socket_reset;
#[cfg(unix)]
mod stdin_compat;
#[cfg(unix)]
mod stdio_fds;
pub mod tcp_compat;
mod time_zone;
#[cfg(unix)]
mod tty_compat;
pub(crate) mod udp_compat;
pub(crate) mod udp_options;

pub(crate) mod ts_cjs_interop;
pub(crate) mod tsc_worker;

pub(crate) mod runtime_parts;
pub(crate) mod runtime_profile;

pub(crate) mod unhandled;

pub(crate) mod unix_socket;

mod fast_bytes;

mod buffer_text;

mod vitest_hoist;

pub(crate) mod perf_profile;
pub(crate) mod stable_file;

#[cfg(all(test, unix))]
#[path = "../tests/common/program.rs"]
mod test_program;
