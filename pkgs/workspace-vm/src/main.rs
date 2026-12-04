mod cli;
mod contract;
use clap::Parser;
use cli::{Action, Cli, Operation, Override};
use contract::Contract;
mod service;
mod ssh;
mod state;
use service::Job;
use state::{Resources, State, Workspace};
use std::{
    env,
    error::Error,
    fs::{self, File, OpenOptions},
    io::{IsTerminal, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
// Supplied by tool.nix at build time, including for non-interactive entry points.
const TOOL_SEARCH_PATH: &str = env!("WORKSPACE_VM_PATH");

// Runtime inputs passed by the service to its hypervisor adapter.
const WORKSPACE_DIR_ENV: &str = "WORKSPACE_VM_CWD";
const MAC_ADDRESS_ENV: &str = "WORKSPACE_VM_MAC";
const HOST_PORT_ENV: &str = "WORKSPACE_VM_PORT";
// Set only for workspaces that override the profile's VM size.
const CPU_COUNT_ENV: &str = "WORKSPACE_VM_CPUS";
const MEMORY_MIB_ENV: &str = "WORKSPACE_VM_MEMORY_MIB";

const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(45);

type Result<T> = std::result::Result<T, Box<dyn Error>>;
fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if !status.success() {
        return Err(format!("{command:?}: {status}").into());
    }
    Ok(())
}

fn mkdir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    Ok(())
}

fn file(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?)
}

fn encode(path: &Path) -> String {
    path.as_os_str()
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn decode(encoded_path: &str) -> Result<PathBuf> {
    if !encoded_path.is_ascii() || encoded_path.len() % 2 != 0 {
        return Err("invalid encoded path".into());
    }
    Ok(std::ffi::OsString::from_vec(
        (0..encoded_path.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&encoded_path[i..i + 2], 16))
            .collect::<std::result::Result<_, _>>()?,
    )
    .into())
}

fn resolve_state_dir(override_dir: Option<PathBuf>) -> Result<PathBuf> {
    let path = match override_dir {
        Some(path) => path,
        None => match env::var_os("XDG_STATE_HOME").filter(|value| !value.is_empty()) {
            Some(path) => PathBuf::from(path).join("workspace-vm"),
            None => PathBuf::from(env::var("HOME")?).join(".local/state/workspace-vm"),
        },
    };
    if !path.is_absolute() {
        return Err("state directory must be absolute".into());
    }
    Ok(path)
}

enum SshTransport {
    Vsock { socket: PathBuf },
    Loopback { host_port: u16 },
}

/// Inputs to the hypervisor adapter: the immutable guest profile and the
/// workspace-specific devices selected for this boot.
struct VmParameters {
    contract: Contract,
    workspace_dir: String,
    host_home: PathBuf,
    mac_address: String,
    ssh_transport: SshTransport,
    resources: Resources,
}

impl VmParameters {
    fn from_runner(contract: Contract) -> Result<Self> {
        let workspace_dir = env::var(WORKSPACE_DIR_ENV)?;
        if !Path::new(&workspace_dir).is_absolute() || workspace_dir.contains(',') {
            return Err("invalid workspace path".into());
        }
        let ssh_transport = if cfg!(target_os = "macos") {
            SshTransport::Vsock {
                socket: env::current_dir()?.join(ssh::SOCKET_NAME),
            }
        } else {
            SshTransport::Loopback {
                host_port: env::var(HOST_PORT_ENV)?.parse()?,
            }
        };
        Ok(Self {
            contract,
            workspace_dir,
            host_home: PathBuf::from(env::var_os("HOME").ok_or("HOME is not set")?),
            mac_address: env::var(MAC_ADDRESS_ENV)?,
            ssh_transport,
            resources: Resources {
                cpus: env::var(CPU_COUNT_ENV)
                    .ok()
                    .map(|n| n.parse())
                    .transpose()?,
                memory_mib: env::var(MEMORY_MIB_ENV)
                    .ok()
                    .map(|n| n.parse())
                    .transpose()?,
            },
        })
    }
}

fn device(parameters: &VmParameters, hypervisor: &Path, args: &[String]) -> Result<()> {
    let VmParameters {
        contract,
        workspace_dir,
        host_home,
        mac_address,
        ssh_transport,
        resources,
    } = parameters;
    let mut host_share_dirs = Vec::new();
    for share in &contract.host_shares {
        let dir = host_home.join(&share.host_path);
        // The share must exist at boot even if its owner has not run yet.
        mkdir(&dir)?;
        match dir.to_str() {
            Some(dir) if !dir.contains(',') => host_share_dirs.push(dir.to_owned()),
            _ => return Err("invalid host share path".into()),
        }
    }
    let mut host_share_matches = vec![0; host_share_dirs.len()];
    let mut cmd = Command::new(hypervisor);
    let auth_disk = format!(
        "virtio-blk,path={}/{}",
        contract.auth.directory, contract.auth.image
    );
    let interface = format!("user,id={}", contract.device.interface_id);
    let (mut shares, mut nics, mut routes) = (0, 0, 0);
    let mut auth_matched = false;
    let (mut cpu_matches, mut memory_matches) = (0, 0);
    let mut preceding_arg = "";
    for arg in args {
        // vfkit takes "--cpus N --memory MiB"; QEMU takes "-smp N -m <MiB>M".
        let option = std::mem::replace(&mut preceding_arg, arg);
        if let (Some(cpus), "--cpus" | "-smp") = (resources.cpus, option) {
            cmd.arg(cpus.to_string());
            cpu_matches += 1;
            continue;
        }
        if let Some(memory_mib) = resources.memory_mib {
            let plain_mib = arg
                .strip_suffix('M')
                .is_some_and(|number| number.bytes().all(|b| b.is_ascii_digit()));
            let replacement = match option {
                "--memory" => Some(memory_mib.to_string()),
                "-m" if plain_mib => Some(format!("{memory_mib}M")),
                _ => None,
            };
            if let Some(replacement) = replacement {
                cmd.arg(replacement);
                memory_matches += 1;
                continue;
            }
        }
        if cfg!(target_os = "macos") && arg == "virtio-serial,stdio" {
            cmd.arg("virtio-serial,logFilePath=boot.log");
            continue;
        }
        if cfg!(target_os = "macos") && arg == &auth_disk {
            cmd.arg(format!("{auth_disk},readonly"));
            auth_matched = true;
            continue;
        }
        if let SshTransport::Loopback { host_port } = ssh_transport {
            if arg == &interface {
                cmd.arg(format!(
                    "{arg},hostfwd=tcp:127.0.0.1:{host_port}-:{}",
                    contract.ssh_port
                ));
                routes += 1;
                continue;
            }
        }
        cmd.arg(
            arg.split(',')
                .map(|field| match field.split_once('=') {
                    Some((name @ ("path" | "sharedDir"), value))
                        if value == contract.device.share_placeholder =>
                    {
                        shares += 1;
                        format!("{name}={workspace_dir}")
                    }
                    Some((name @ ("path" | "sharedDir"), value)) => {
                        let host_share = contract
                            .host_shares
                            .iter()
                            .position(|share| share.placeholder == value);
                        match host_share {
                            Some(index) => {
                                host_share_matches[index] += 1;
                                format!("{name}={}", host_share_dirs[index])
                            }
                            None => field.to_owned(),
                        }
                    }
                    Some(("mac", value)) if value == contract.device.mac_placeholder => {
                        nics += 1;
                        format!("mac={mac_address}")
                    }
                    _ => field.to_owned(),
                })
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    if let SshTransport::Vsock { socket } = ssh_transport {
        cmd.arg("--device").arg(format!(
            "virtio-vsock,port={},socketURL={},connect",
            contract.ssh_port,
            socket.display()
        ));
        routes += 1;
    }
    if (shares, nics, routes) != (1, 1, 1)
        || host_share_matches.iter().any(|&matches| matches != 1)
        || cpu_matches != usize::from(resources.cpus.is_some())
        || memory_matches != usize::from(resources.memory_mib.is_some())
        || (cfg!(target_os = "macos") && !auth_matched)
    {
        return Err("unexpected hypervisor arguments; refusing to boot".into());
    }
    Err(cmd.exec().into())
}

async fn boot(state: &State, workspace: &Workspace) -> Result<()> {
    let generation = state
        .active(workspace.id)
        .await?
        .ok_or("no selected generation")?;
    let generation_dir = state.gen_dir(workspace.id, generation.id);
    if generation_dir.join(ssh::SOCKET_NAME).exists() {
        fs::remove_file(generation_dir.join(ssh::SOCKET_NAME))?;
    }
    let mut runner = Command::new(generation_dir.join("runner/bin/microvm-run"));
    runner
        .current_dir(generation_dir)
        .env(WORKSPACE_DIR_ENV, &workspace.path)
        .env(MAC_ADDRESS_ENV, &workspace.mac)
        .env(HOST_PORT_ENV, workspace.port.to_string());
    if let Some(cpus) = workspace.resources.cpus {
        runner.env(CPU_COUNT_ENV, cpus.to_string());
    }
    if let Some(memory_mib) = workspace.resources.memory_mib {
        runner.env(MEMORY_MIB_ENV, memory_mib.to_string());
    }
    Err(runner.exec().into())
}

/// The returned file holds the exclusive lock until dropped.
fn try_exclusive(lock_file: File) -> Result<Option<File>> {
    match lock_file.try_lock() {
        Ok(()) => Ok(Some(lock_file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

async fn reap_one(state: &State, workspace_id: i64) -> Result<()> {
    let workspace_dir = state.dir(workspace_id);
    if !workspace_dir.is_dir() {
        return Ok(());
    }
    let Some(_lifecycle_guard) = try_exclusive(state.lifecycle_lock(workspace_id)?)? else {
        return Ok(());
    };
    let Some(_no_sessions_guard) = try_exclusive(state.session_lock(workspace_id)?)? else {
        state.clear_idle(workspace_id).await?;
        return Ok(());
    };
    let job = Job::new(state, workspace_id)?;
    match ServiceState::observe(state, workspace_id, &job).await? {
        ServiceState::Stopped => state.clear_idle(workspace_id).await?,
        ServiceState::Running(generation) => {
            if state.expired(workspace_id).await? {
                job.shutdown(
                    &state.gen_dir(workspace_id, generation.id),
                    DEFAULT_SHUTDOWN_TIMEOUT,
                )
                .await?;
                state.clear_idle(workspace_id).await?;
            }
        }
    }
    Ok(())
}

async fn reap(root: PathBuf) -> Result<()> {
    if !State::database_path(&root).exists() {
        return Ok(());
    }
    let state = State::open(root).await?;
    let mut failed = false;
    for id in state.ids().await? {
        if let Err(e) = reap_one(&state, id).await {
            eprintln!("workspace {id}: {e}");
            failed = true
        }
    }
    if failed {
        Err("reaping one or more workspaces failed".into())
    } else {
        Ok(())
    }
}

enum ServiceState {
    Stopped,
    Running(state::Generation),
}

impl ServiceState {
    // Observe under the workspace lifecycle lock; external service failures remain possible.
    async fn observe(state: &State, workspace_id: i64, job: &Job) -> Result<Self> {
        if !job.live()? {
            return Ok(Self::Stopped);
        }
        let generation = state
            .active(workspace_id)
            .await?
            .ok_or("untracked running service")?;
        Ok(Self::Running(generation))
    }
}

struct LockedWorkspace {
    workspace: Workspace,
    lifecycle_lock: File,
    job: Job,
}

enum ObservedVm {
    NotCreated,
    Created(LockedWorkspace, ServiceState),
}

impl LockedWorkspace {
    async fn observe(state: &State, workspace: Workspace) -> Result<(Self, ServiceState)> {
        mkdir(&state.dir(workspace.id))?;
        let lifecycle_lock = state.lifecycle_lock(workspace.id)?;
        lifecycle_lock.lock()?;
        let job = Job::new(state, workspace.id)?;
        let service = ServiceState::observe(state, workspace.id, &job).await?;
        Ok((
            Self {
                workspace,
                lifecycle_lock,
                job,
            },
            service,
        ))
    }
}

async fn workspace_context(root: PathBuf) -> Result<(State, String)> {
    let cwd = env::current_dir()?.canonicalize()?;
    let path = cwd.to_str().ok_or("workspace path is not UTF-8")?;
    if path.contains(',') {
        return Err("workspace path contains a hypervisor delimiter (comma)".into());
    }
    let state = State::open(root).await?;
    if state.root.starts_with(&cwd) || cwd.starts_with(&state.root) {
        return Err("workspace overlaps private VM state".into());
    }
    Ok((state, path.to_owned()))
}

#[derive(Clone, Copy)]
enum ManagementAction {
    Status,
    Stop,
}

async fn manage(state: &State, path: &str, action: ManagementAction) -> Result<()> {
    let observed = match state.find(path).await? {
        None => ObservedVm::NotCreated,
        Some(id) => {
            let (locked, service) =
                LockedWorkspace::observe(state, state.workspace(id).await?).await?;
            ObservedVm::Created(locked, service)
        }
    };
    match (action, observed) {
        (ManagementAction::Status, ObservedVm::NotCreated) => {
            println!("not created\t{path}");
            return Ok(());
        }
        (ManagementAction::Stop, ObservedVm::NotCreated) => Ok(()),
        (ManagementAction::Status, ObservedVm::Created(locked, service)) => {
            let label = match service {
                ServiceState::Stopped => "stopped",
                ServiceState::Running(_) => "running",
            };
            let Resources { cpus, memory_mib } = locked.workspace.resources;
            let or_default = |value: Option<String>| value.unwrap_or("default".into());
            println!(
                "{label}\t{}\tcpus={}\tmemory={}\t{path}",
                locked.workspace.mac,
                or_default(cpus.map(|count| count.to_string())),
                or_default(memory_mib.map(|mib| format!("{mib}M"))),
            );
            return Ok(());
        }
        (ManagementAction::Stop, ObservedVm::Created(locked, service)) => {
            let workspace_id = locked.workspace.id;
            match service {
                ServiceState::Stopped => (),
                ServiceState::Running(generation) => {
                    locked
                        .job
                        .shutdown(
                            &state.gen_dir(workspace_id, generation.id),
                            DEFAULT_SHUTDOWN_TIMEOUT,
                        )
                        .await?
                }
            }
            return state.clear_idle(workspace_id).await;
        }
    }
}

struct LeasedSession {
    workspace: Workspace,
    generation_id: i64,
    lease: File,
}

async fn acquire_session(
    state: &State,
    path: &str,
    contract: &Contract,
    runner: &str,
    store: &str,
    requested_cpus: Option<Override>,
    requested_memory: Option<Override>,
) -> Result<LeasedSession> {
    let workspace = state.ensure(path).await?;
    let (locked, service) = LockedWorkspace::observe(state, workspace).await?;
    let resources = Resources {
        cpus: Override::apply(requested_cpus, locked.workspace.resources.cpus),
        memory_mib: Override::apply(requested_memory, locked.workspace.resources.memory_mib),
    };
    let resources_changed = resources != locked.workspace.resources;
    let generation_id = match service {
        ServiceState::Running(generation) => {
            if resources_changed {
                return Err(
                    "CPU or memory setting changed: stop this workspace before starting it with the new values"
                        .into(),
                );
            }
            if generation.runner != runner || generation.store != store {
                return Err(
                    "profile changed: stop this workspace before starting the new generation"
                        .into(),
                );
            }
            generation.id
        }
        ServiceState::Stopped => {
            if resources_changed {
                let host_cpus = std::thread::available_parallelism()?.get();
                if resources.cpus.is_some_and(|cpus| cpus as usize > host_cpus) {
                    return Err(format!("this host has only {host_cpus} CPUs").into());
                }
                // The service reads the stored values when it boots the VM.
                state.set_resources(locked.workspace.id, resources).await?;
            }
            start_generation(state, &locked, contract, runner, store).await?
        }
    };
    let LockedWorkspace {
        workspace,
        lifecycle_lock,
        ..
    } = locked;
    let lease = state.session_lock(workspace.id)?;
    lease.lock_shared()?;
    state.clear_idle(workspace.id).await?;
    ssh::ready(contract, state, &workspace, generation_id)?;
    ssh::ensure_forwards(contract, state, &workspace, generation_id)?;
    drop(lifecycle_lock);
    Ok(LeasedSession {
        workspace,
        generation_id,
        lease,
    })
}

impl LeasedSession {
    async fn release(self, state: &State) -> Result<()> {
        let Self {
            workspace, lease, ..
        } = self;
        drop(lease);
        let guard = state.lifecycle_lock(workspace.id)?;
        guard.lock()?;
        if let Some(_no_sessions_guard) = try_exclusive(state.session_lock(workspace.id)?)? {
            state.expired(workspace.id).await?;
        }
        Ok(())
    }
}

async fn start_generation(
    state: &State,
    locked: &LockedWorkspace,
    contract: &Contract,
    runner: &str,
    store: &str,
) -> Result<i64> {
    let workspace = &locked.workspace;
    let generation_id = state.prepare(workspace.id, runner, store).await?;
    let generation_dir = state.gen_dir(workspace.id, generation_id);
    mkdir(&generation_dir)?;
    if generation_dir.join(ssh::SOCKET_NAME).as_os_str().len() >= 100
        || generation_dir
            .to_str()
            .ok_or("invalid state path")?
            .contains(',')
    {
        return Err("choose a shorter XDG_STATE_HOME without commas".into());
    }
    run(Command::new("nix-store")
        .args(["--realise", runner, "--add-root"])
        .arg(generation_dir.join("runner")))?;
    ssh::seed(contract, &generation_dir)?;
    locked.job.start(state, workspace.id).await?;
    Ok(generation_id)
}

async fn dispatch(cli: Cli) -> Result<()> {
    match cli.command.unwrap_or(Operation::Workspace(Action::Session)) {
        Operation::Device {
            contract,
            hypervisor,
            args,
        } => {
            let parameters = VmParameters::from_runner(Contract::load(&contract)?)?;
            device(&parameters, &hypervisor, &args)
        }
        Operation::Reap => reap(resolve_state_dir(cli.state_dir)?).await,
        Operation::Boot { root, workspace_id } => {
            let state = State::open(decode(&root)?).await?;
            boot(&state, &state.workspace(workspace_id).await?).await
        }
        Operation::Proxy {
            tunnel,
            root,
            workspace_id,
            generation_id,
        } => {
            let state = State::open(decode(&root)?).await?;
            ssh::proxy(
                &state,
                &state.workspace(workspace_id).await?,
                generation_id,
                tunnel,
            )
        }
        Operation::Workspace(action) => {
            let (state, path) = workspace_context(resolve_state_dir(cli.state_dir)?).await?;
            if matches!(action, Action::Status | Action::Stop)
                && (cli.cpus.is_some() || cli.memory.is_some())
            {
                return Err("--cpus and --memory apply only when starting a session".into());
            }
            let select_command: fn(&Contract) -> &str = match action {
                Action::Status => return manage(&state, &path, ManagementAction::Status).await,
                Action::Stop => return manage(&state, &path, ManagementAction::Stop).await,
                Action::Session => |profile| &profile.session_command,
                Action::Shell => |profile| &profile.shell_command,
            };
            let contract = Contract::load(
                &cli.contract
                    .ok_or("session requires a packaged VM profile")?,
            )?;
            let session = acquire_session(
                &state,
                &path,
                &contract,
                &cli.runner.ok_or("missing VM runner")?,
                &cli.store.ok_or("missing guest store")?,
                cli.cpus,
                cli.memory,
            )
            .await?;
            let result = ssh::run_session(
                &contract,
                &state,
                &session.workspace,
                session.generation_id,
                select_command(&contract),
            );
            session.release(&state).await?;
            result
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    env::set_var("PATH", TOOL_SEARCH_PATH);
    if let Err(e) = dispatch(Cli::parse()).await {
        eprintln!("workspace-vm: {e}");
        std::process::exit(1)
    }
}
