use super::*;
use service_manager::*;
use sha2::{Digest, Sha256};

async fn request_shutdown(generation_dir: &Path, timeout: Duration) -> Result<()> {
    use rustix::process::{kill_process_group, Pid, Signal};

    // The VM is supervised separately. Isolate the helper and its subprocesses
    // (e.g. socat) so timing it out cannot signal the VM or the launcher.
    let mut helper =
        tokio::process::Command::new(generation_dir.join("runner/bin/microvm-shutdown"))
            .current_dir(generation_dir)
            .process_group(0)
            .kill_on_drop(true)
            .spawn()?;
    let status = match tokio::time::timeout(timeout, helper.wait()).await {
        Ok(result) => result?,
        Err(_) => {
            let group = helper
                .id()
                .and_then(|id| Pid::from_raw(id as i32))
                .ok_or("missing shutdown helper PID")?;
            match kill_process_group(group, Signal::KILL) {
                Ok(()) | Err(rustix::io::Errno::SRCH) => (),
                Err(error) => return Err(error.into()),
            }
            helper.wait().await?;
            return Err(format!(
                "shutdown helper timed out after {timeout:?}; VM was not force-stopped"
            )
            .into());
        }
    };
    if !status.success() {
        return Err(format!("shutdown helper exited with {status}").into());
    }
    Ok(())
}

pub struct Job {
    mgr: Box<dyn ServiceManager>,
    label: ServiceLabel,
}
impl Job {
    pub fn new(state: &State, workspace_id: i64) -> Result<Self> {
        let mut mgr = <dyn ServiceManager>::native()?;
        mgr.set_level(ServiceLevel::User)?;
        let root_hash = format!("{:x}", Sha256::digest(state.root.as_os_str().as_bytes()));
        let label = format!("org.workspace-vm.w{}-{workspace_id}", &root_hash[..16]).parse()?;
        Ok(Self { mgr, label })
    }

    fn status(&self) -> Result<ServiceStatus> {
        Ok(self.mgr.status(ServiceStatusCtx {
            label: self.label.clone(),
        })?)
    }

    pub fn live(&self) -> Result<bool> {
        Ok(self.status()? == ServiceStatus::Running)
    }

    pub async fn start(&self, state: &State, workspace_id: i64) -> Result<()> {
        // Only Nix store paths, numeric IDs and hex strings appear in units;
        // workspace paths may contain shell/systemd metacharacters.
        let exe = env::current_exe()?;
        let revision = exe.to_str().ok_or("non-UTF8 launcher path")?;
        // The immutable executable identifies the unit definition; the other
        // arguments are constant for this workspace. The caller holds its lock.
        let status = self.status()?;
        if status == ServiceStatus::Running {
            return Err("service already running".into());
        }
        if status == ServiceStatus::NotInstalled || !state.installed(workspace_id, revision).await?
        {
            self.mgr.install(ServiceInstallCtx {
                label: self.label.clone(),
                program: exe.clone(),
                args: vec![
                    "boot".into(),
                    encode(&state.root).into(),
                    workspace_id.to_string().into(),
                ],
                contents: None,
                username: None,
                working_directory: None,
                environment: None,
                autostart: false,
                restart_policy: RestartPolicy::Never,
            })?;
            // service-manager 0.11 writes the systemd unit but does not reload
            // the user manager with autostart=false. Only reload after a write.
            #[cfg(target_os = "linux")]
            run(Command::new("systemctl").args(["--user", "daemon-reload"]))?;
            state.record_install(workspace_id, revision).await?;
        }
        self.mgr.start(ServiceStartCtx {
            label: self.label.clone(),
        })?;
        Ok(())
    }

    pub async fn shutdown(&self, generation_dir: &Path, timeout: Duration) -> Result<()> {
        let deadline = tokio::time::Instant::now() + timeout;
        if !self.live()? {
            return Ok(());
        }
        request_shutdown(
            generation_dir,
            deadline.saturating_duration_since(tokio::time::Instant::now()),
        )
        .await?;
        loop {
            if !self.live()? {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(
                    "VM has not stopped; refusing to replace the running generation".into(),
                );
            }
            tokio::time::sleep_until(
                deadline.min(tokio::time::Instant::now() + Duration::from_secs(1)),
            )
            .await;
        }
    }
}
