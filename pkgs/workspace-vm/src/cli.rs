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
    /// Virtual CPUs of this workspace's VM, or "default" for the profile's count.
    /// Remembered per workspace; changing it requires a stopped VM.
    // Not global: the device adapter must pass the hypervisor's own --cpus and
    // --memory through untouched.
    #[arg(long, value_name = "COUNT", value_parser = parse_cpus)]
    pub cpus: Option<Override>,
    /// Memory ceiling of this workspace's VM in MiB or with a G/M suffix, or
    /// "default". Remembered per workspace; changing it requires a stopped VM.
    #[arg(long, value_name = "SIZE", value_parser = parse_memory)]
    pub memory: Option<Override>,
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

/// A per-workspace replacement for a value the VM profile fixes.
#[derive(Clone, Copy)]
pub enum Override {
    ProfileDefault,
    Value(u32),
}

impl Override {
    pub fn apply(requested: Option<Self>, stored: Option<u32>) -> Option<u32> {
        match requested {
            None => stored,
            Some(Self::ProfileDefault) => None,
            Some(Self::Value(value)) => Some(value),
        }
    }
}

fn parse_cpus(text: &str) -> Result<Override, String> {
    if text == "default" {
        return Ok(Override::ProfileDefault);
    }
    match text.parse() {
        Ok(count) if count >= 1 => Ok(Override::Value(count)),
        _ => Err("expected a positive CPU count or \"default\"".into()),
    }
}

fn parse_memory(text: &str) -> Result<Override, String> {
    const MINIMUM_MIB: u32 = 512;

    if text == "default" {
        return Ok(Override::ProfileDefault);
    }
    let (number, mib_per_unit) = match text.strip_suffix(['G', 'g']) {
        Some(number) => (number, 1024),
        None => (text.strip_suffix(['M', 'm']).unwrap_or(text), 1),
    };
    match number
        .parse::<u32>()
        .ok()
        .and_then(|amount| amount.checked_mul(mib_per_unit))
    {
        Some(mib) if mib >= MINIMUM_MIB => Ok(Override::Value(mib)),
        _ => Err(format!(
            "expected at least {MINIMUM_MIB}M, such as 8G or 8192M, or \"default\""
        )),
    }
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
