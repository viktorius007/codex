// Aggregates all former standalone integration tests as modules.
#[path = "bash_startup_tests.rs"]
mod bash_startup;
mod bundled_bwrap;
mod bwrap_path;
#[path = "lifetime_tests.rs"]
mod lifetime;
mod managed_proxy;
mod sandbox;
