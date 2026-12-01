use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "workspace-vm", about = "Manage this directory's workspace VM")]
pub struct Cli {
    /// Absolute VM state directory (default: workspace-vm under the XDG state directory).
    #[arg(
        long,
        global = true,
        env = "WORKSPACE_VM_STATE_DIR",
        value_name = "DIR"
    )]
    pub state_dir: Option<std::path::PathBuf>,
    // Supplied by the Nix wrapper. Supervisor and proxy calls need none of them.
    #[arg(long, hide = true)]
    pub contract: Option<String>,
    #[arg(long, hide = true)]
    pub runner: Option<String>,
    #[arg(long, hide = true)]
    pub store: Option<String>,
    #[command(subcommand)]
    pub command: Option<Operation>,
}

#[derive(Subcommand)]
pub enum Operation {
    #[command(flatten)]
    Workspace(Action),
    /// Stop workspaces whose idle grace period has expired.
    Reap,
    #[command(hide = true)]
    Boot { root: String, workspace_id: i64 },
    #[command(hide = true)]
    Proxy {
        /// Infrastructure connections do not count as active user sessions.
        #[arg(long)]
        tunnel: bool,
        root: String,
        workspace_id: i64,
        generation_id: i64,
    },
    #[command(hide = true)]
    Device {
        contract: String,
        hypervisor: std::path::PathBuf,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Subcommand)]
pub enum Action {
    /// Run the profile's default guest command in an independent session (the default).
    Session,
    /// Open an interactive guest shell in the mounted workspace.
    Shell,
    /// Show the service state without creating a VM.
    Status,
    /// Request a graceful shutdown of this workspace's VM.
    Stop,
}
