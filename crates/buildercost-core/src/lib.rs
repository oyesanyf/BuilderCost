pub mod ai_providers;
pub mod autoresearch;
pub mod benchmarks;
pub mod build_spec;
pub mod chat_engine;
pub mod config;
pub mod diagram_loader;
pub mod estimator;
pub mod excel_report;
pub mod geocoder;
pub mod lean_bridge;
pub mod ollama_provisioner;
pub mod parallel;
pub mod persistence;
pub mod pricing_engine;
pub mod process;
pub mod report_verifier;
pub mod rl_engine;
pub mod room_coder;
pub mod schemas;
pub mod tool_provisioner;

/// Initialize structured tracing subscriber cleanly (used by server/CLI binaries).
pub fn init_tracing_subscriber() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}
