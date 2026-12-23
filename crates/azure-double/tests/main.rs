//! The integration tests of `azure-double`, built as one test executable. Each file in this
//! directory is a module, so `cargo test -p azure-double --test main <file>::` runs one file's
//! tests. The tests that need tools outside the Rust toolchain stay their own targets, which
//! `Cargo.toml` names with `required-features`.

mod support;

mod addressing;
mod app_configuration;
mod arm_deployments;
mod arm_resource_groups;
mod arm_subscription_audience;
mod arm_subscriptions;
mod arm_tenants;
mod authority_metadata;
mod bind;
mod certificate;
mod cli;
mod client;
mod cloud_settings;
mod devops_agents;
mod devops_jobs;
mod devops_pipelines;
mod devops_reports;
mod devops_scenarios;
mod directory;
mod entra;
mod entra_alias;
mod entra_https_metadata;
mod entra_instance;
mod entra_service_time;
mod entra_tenancy;
mod fault;
mod flag;
mod graph_bearer;
mod graph_service_principals;
mod init;
mod key_vault_authorization;
mod key_vault_backup;
mod key_vault_endpoint;
mod key_vault_service_time;
mod key_vault_wildcard_origin;
mod managed_identity;
mod management;
mod monitor;
mod portal;
mod process_helper;
mod registry;
mod request;
mod seed;
mod start;
mod storage;
mod tenant;
mod time;
mod version;
