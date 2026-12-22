mod branch_protection;
mod github;
mod msi_build;
mod release_msi;
mod secrets;
mod ship;
mod wix_util;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};

use crate::branch_protection::{run_setup_branch_protection, BranchProtectionOptions};
use crate::github::{detect_repo_root, DEFAULT_REPO};
use crate::msi_build::{build_msi, MsiBuildOptions, DEFAULT_VERSION};
use crate::release_msi::{run_release_msi, ReleaseMsiOptions};
use crate::secrets::verify_blank_secret_defaults;
use crate::ship::{run_ship, ShipOptions, DEFAULT_WAIT_TIMEOUT_SECS};
use crate::wix_util::DEFAULT_SIGN_SUBJECT;

#[derive(Parser, Debug)]
#[command(
    name = "buildercost-cli",
    version,
    about = "BuilderCost Studio native Rust CLI for secret verification, MSI packaging, PR shipping, GitHub releases, and branch protection."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Args, Debug)]
struct MsiBuildArgs {
    #[arg(long)]
    repo_root: Option<PathBuf>,
    #[arg(long, default_value = DEFAULT_VERSION)]
    version: String,
    #[arg(long, default_value = "dist/msi")]
    output_dir: PathBuf,
    #[arg(long)]
    skip_lean_build: bool,
    #[arg(long)]
    skip_service_build: bool,
    #[arg(long)]
    copy_artifact_dir: Option<PathBuf>,
    #[arg(long, default_value = "")]
    sign_thumbprint: String,
    #[arg(long, default_value = "")]
    sign_pfx: String,
    #[arg(long, default_value = "")]
    sign_pfx_password: String,
    #[arg(long, default_value = DEFAULT_SIGN_SUBJECT)]
    sign_subject: String,
    #[arg(long)]
    require_trusted_cert: bool,
    #[arg(long, default_value = "")]
    trusted_signing_endpoint: String,
    #[arg(long, default_value = "")]
    trusted_signing_account: String,
    #[arg(long, default_value = "")]
    trusted_signing_profile: String,
    #[arg(long, default_value = "")]
    trusted_signing_dlib: String,
    #[arg(long)]
    allow_unsigned: bool,
    #[arg(long)]
    skip_ice_validation: bool,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Verify all 24+ secret defaults are strictly blank in config.rs and backend/.env.example
    VerifyBlankSecrets {
        #[arg(long)]
        repo_root: Option<PathBuf>,
        #[arg(long)]
        stage_dir: Option<PathBuf>,
    },
    /// Build, ICE-validate, manifest, and Authenticode-sign the all-Rust Windows MSI installer
    MsiBuild(Box<MsiBuildArgs>),
    /// Ship changes via solo-developer reviewed PR to protected main
    Ship {
        #[arg(long, default_value = "chore: verified BuilderCost Studio update")]
        title: String,
        #[arg(
            long,
            default_value = "Automated Solo-Developer PR verified by BuilderCost Invariant Bot, RAPTOR Security Scans, and Lean 4 formal proofs."
        )]
        body: String,
        #[arg(long, default_value_t = DEFAULT_WAIT_TIMEOUT_SECS)]
        wait_timeout: u64,
        #[arg(long)]
        no_merge: bool,
        #[arg(long = "required-check")]
        required_checks: Vec<String>,
    },
    /// Upload BuilderCost Studio MSI installer, SHA-256, manifest & .cer to GitHub Releases
    ReleaseMsi {
        #[arg(long, default_value = DEFAULT_VERSION)]
        version: String,
        #[arg(long, default_value = "")]
        tag: String,
        #[arg(long, default_value = "dist/msi")]
        msi_dir: PathBuf,
    },
    /// Configure solo-developer branch protection, rulesets, and security alerts on GitHub
    SetupBranchProtection {
        #[arg(long, default_value = DEFAULT_REPO)]
        repo: String,
        #[arg(long, default_value = "main")]
        branch: String,
        #[arg(long)]
        verify_only: bool,
    },
}

fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::VerifyBlankSecrets {
            repo_root,
            stage_dir,
        } => {
            let root = repo_root.unwrap_or_else(detect_repo_root);
            let _ = verify_blank_secret_defaults(&root, stage_dir.as_deref())?;
            println!(
                "OK: Verified all required secret defaults are strictly blank in config.rs and backend/.env.example."
            );
            Ok(())
        }
        Commands::MsiBuild(args) => {
            let a = *args;
            build_msi(MsiBuildOptions {
                repo_root: a.repo_root,
                version: a.version,
                output_dir: a.output_dir,
                skip_lean_build: a.skip_lean_build,
                skip_service_build: a.skip_service_build,
                copy_artifact_dir: a.copy_artifact_dir,
                sign_thumbprint: a.sign_thumbprint,
                sign_pfx: a.sign_pfx,
                sign_pfx_password: a.sign_pfx_password,
                sign_subject: a.sign_subject,
                require_trusted_cert: a.require_trusted_cert,
                trusted_signing_endpoint: a.trusted_signing_endpoint,
                trusted_signing_account: a.trusted_signing_account,
                trusted_signing_profile: a.trusted_signing_profile,
                trusted_signing_dlib: a.trusted_signing_dlib,
                allow_unsigned: a.allow_unsigned,
                skip_ice_validation: a.skip_ice_validation,
            })?;
            Ok(())
        }
        Commands::Ship {
            title,
            body,
            wait_timeout,
            no_merge,
            required_checks,
        } => run_ship(ShipOptions {
            title,
            body,
            wait_timeout,
            no_merge,
            required_checks,
        }),
        Commands::ReleaseMsi {
            version,
            tag,
            msi_dir,
        } => run_release_msi(ReleaseMsiOptions {
            version,
            tag,
            msi_dir,
        }),
        Commands::SetupBranchProtection {
            repo,
            branch,
            verify_only,
        } => run_setup_branch_protection(BranchProtectionOptions {
            repo,
            branch,
            verify_only,
        }),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[ERROR] {err:#}");
            ExitCode::FAILURE
        }
    }
}
