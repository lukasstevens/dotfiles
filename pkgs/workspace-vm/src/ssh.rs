use super::*;
use std::{
    io::{self, Read},
    net::{Shutdown, TcpStream},
    os::unix::net::UnixStream,
};

// Runtime files in the generation directory.
pub const SOCKET_NAME: &str = "ssh.sock";
const PORT_FORWARD_CONTROL_SOCKET: &str = "port-fwds.sock";
const PORT_FORWARD_LOG: &str = "port-fwds.log";
pub const HOST_ALIAS: &str = "workspace";
const CLIENT_KEY: &str = "client";
const KNOWN_HOSTS: &str = "known_hosts";

// Atomically publish all boot credentials together. Only the guest host key and
// client *public* key enter the read-only disk, never the SSH client private key.
pub fn seed(contract: &Contract, generation_dir: &Path) -> Result<()> {
    let auth = &contract.auth;
    if generation_dir.join(&auth.directory).is_dir() {
        return Ok(());
    }
    let tmp = tempfile::tempdir_in(generation_dir)?;
    let dir = tmp.path();
    mkdir(&dir.join("seed"))?;
    let host_key = format!("seed/{}", auth.host_key);
    for key in [CLIENT_KEY, &host_key] {
        run(Command::new("ssh-keygen").current_dir(dir).args([
            "-q",
            "-t",
            &auth.key_type,
            "-N",
            "",
            "-C",
            "workspace-vm",
            "-f",
            key,
        ]))?;
    }
    fs::rename(
        dir.join(format!("{CLIENT_KEY}.pub")),
        dir.join("seed").join(&auth.client_public_key),
    )?;
    let host = fs::read_to_string(dir.join(format!("{host_key}.pub")))?;
    fs::write(dir.join(KNOWN_HOSTS), format!("{HOST_ALIAS} {host}"))?;
    File::create(dir.join(&auth.image))?.set_len(u64::from(auth.size_mib) * 1024 * 1024)?;
    // / is root:root 0700. sshd gets a public copy of the authorized key
    // through the guest's workspace-ssh-identity oneshot.
    run(Command::new("mke2fs").current_dir(dir).args([
        "-q",
        "-t",
        &auth.fs_type,
        "-F",
        "-E",
        "root_owner=0:0",
        "-d",
        "seed",
        &auth.image,
    ]))?;
    run(Command::new("debugfs").current_dir(dir).args([
        "-w",
        "-R",
        &format!("set_inode_field /{} uid 0", auth.host_key),
        &auth.image,
    ]))?;
    fs::remove_dir_all(dir.join("seed"))?;
    fs::rename(dir, generation_dir.join(&auth.directory))?;
    Ok(())
}

fn copy_stream(
    mut reader: impl Read,
    mut writer: impl Write + Send + 'static,
    shutdown: impl FnOnce() + Send + 'static,
) -> Result<()> {
    std::thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut writer);
        shutdown();
    });
    // ProxyCommand stdout is a binary pipe, not a terminal. Do not leave a
    // partial SSH packet in Rust's line-buffered stdout while waiting for more.
    let mut output = io::stdout().lock();
    let mut buffer = [0; 16384];
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        output.write_all(&buffer[..count])?;
        output.flush()?;
    }
    Ok(())
}

pub fn proxy(state: &State, workspace: &Workspace, generation_id: i64, tunnel: bool) -> Result<()> {
    // Also hold the lease in the SSH transport. If the launcher dies but its
    // SSH child remains connected, the reaper still sees a live session.
    let _lease = if tunnel {
        None
    } else {
        let lease = state.session_lock(workspace.id)?;
        lease.lock_shared()?;
        Some(lease)
    };
    if cfg!(target_os = "macos") {
        let stream =
            UnixStream::connect(state.gen_dir(workspace.id, generation_id).join(SOCKET_NAME))?;
        let shutdown_stream = stream.try_clone()?;
        copy_stream(stream.try_clone()?, stream, move || {
            let _ = shutdown_stream.shutdown(Shutdown::Write);
        })
    } else {
        let stream = TcpStream::connect(("127.0.0.1", workspace.port))?;
        let shutdown_stream = stream.try_clone()?;
        copy_stream(stream.try_clone()?, stream, move || {
            let _ = shutdown_stream.shutdown(Shutdown::Write);
        })
    }
}

pub fn run_session(
    contract: &Contract,
    state: &State,
    workspace: &Workspace,
    generation_id: i64,
    guest_command: &str,
) -> Result<()> {
    let status = command(
        contract,
        state,
        workspace,
        generation_id,
        Transport::Session,
    )?
    .arg(if std::io::stdin().is_terminal() {
        "-t"
    } else {
        "-T"
    })
    .arg(HOST_ALIAS)
    .arg(guest_command)
    .status()?;
    if !status.success() {
        return Err(format!("SSH session exited with {status}").into());
    }
    Ok(())
}

/// Called under the lifecycle lock. The master has a single authenticated
/// connection to this VM; it exits when the VM stops, without pinning a lease.
/// Use a short relative control path: OpenSSH appends a random suffix while
/// binding, which can exceed sun_path even when the VM transport socket fits.
pub fn ensure_forwards(
    contract: &Contract,
    state: &State,
    workspace: &Workspace,
    generation_id: i64,
) -> Result<()> {
    if contract.port_forwards.is_empty() {
        return Ok(());
    }
    let generation = state.gen_dir(workspace.id, generation_id);
    let control_path = generation.join(PORT_FORWARD_CONTROL_SOCKET);
    // SSH runs in the credentials directory, one level below the generation.
    let socket = Path::new("..").join(PORT_FORWARD_CONTROL_SOCKET);
    if control_path.exists() {
        if Command::new("ssh")
            .args(["-F", "/dev/null", "-S"])
            .arg(&socket)
            .current_dir(generation.join(&contract.auth.directory))
            .args(["-O", "check", HOST_ALIAS])
            .stderr(Stdio::null())
            .status()?
            .success()
        {
            return Ok(());
        }
        match fs::remove_file(control_path) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
    }
    // -f waits for all remote binds before returning with ExitOnForwardFailure.
    let mut master = command(contract, state, workspace, generation_id, Transport::Tunnel)?;
    master.args(["-M", "-S"]).arg(socket).args([
        "-fNT",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=2",
    ]);
    for forward in &contract.port_forwards {
        master.arg("-R").arg(format!(
            "127.0.0.1:{}:127.0.0.1:{}",
            forward.guest_port, forward.host_port
        ));
    }
    let log = generation.join(PORT_FORWARD_LOG);
    let status = master
        .arg(HOST_ALIAS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(OpenOptions::new().create(true).append(true).open(&log)?)
        .status()?;
    if !status.success() {
        return Err(format!("SSH port forward failed ({status}); see {}", log.display()).into());
    }
    Ok(())
}

enum Transport {
    Session,
    Tunnel,
}

fn command(
    contract: &Contract,
    state: &State,
    workspace: &Workspace,
    generation_id: i64,
    transport: Transport,
) -> Result<Command> {
    let mut command = Command::new("ssh");
    let exe = env::current_exe()?;
    let proxy = format!(
        // OpenSSH adds `exec` itself when it invokes the proxy via a shell.
        "ProxyCommand='{}' proxy {} {} {generation_id}{}",
        exe.display()
            .to_string()
            .replace('\'', "'\\''")
            .replace('%', "%%"),
        encode(&state.root),
        workspace.id,
        match transport {
            Transport::Session => "",
            Transport::Tunnel => " --tunnel",
        }
    );
    command
        .current_dir(
            state
                .gen_dir(workspace.id, generation_id)
                .join(&contract.auth.directory),
        )
        .args([
            "-F",
            "/dev/null",
            "-o",
            "BatchMode=yes",
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "IdentityAgent=none",
            "-o",
            "ConnectTimeout=3",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "GlobalKnownHostsFile=/dev/null",
            "-o",
            &format!("UserKnownHostsFile=./{KNOWN_HOSTS}"),
            "-o",
            &format!("HostKeyAlias={HOST_ALIAS}"),
            "-i",
            CLIENT_KEY,
            "-l",
            &contract.guest_user,
            "-o",
            &proxy,
        ]);
    Ok(command)
}

pub fn ready(
    contract: &Contract,
    state: &State,
    workspace: &Workspace,
    generation_id: i64,
) -> Result<()> {
    let end = std::time::Instant::now() + Duration::from_secs(90);
    loop {
        let probe = command(
            contract,
            state,
            workspace,
            generation_id,
            Transport::Session,
        )?
        .args(["-T", HOST_ALIAS, "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()?;
        if probe.status.success() {
            return Ok(());
        }
        if std::time::Instant::now() >= end {
            let diagnostic = String::from_utf8_lossy(&probe.stderr);
            return Err(format!(
                "authenticated SSH did not become ready within 90s ({}): {}",
                probe.status,
                diagnostic.trim()
            )
            .into());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}
