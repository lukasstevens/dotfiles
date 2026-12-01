use super::*;
use serde::Deserialize;

// Values have no Rust defaults: Nix builds the guest and both launcher entry
// points from the same immutable contract. Only the wire schema lives here.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Contract {
    version: u32,
    pub guest_user: String,
    pub ssh_port: u16,
    pub session_command: String,
    pub shell_command: String,
    pub auth: Auth,
    pub device: Device,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Auth {
    pub directory: String,
    pub image: String,
    #[serde(rename = "sizeMiB")]
    pub size_mib: u32,
    pub fs_type: String,
    pub key_type: String,
    pub host_key: String,
    pub client_public_key: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Device {
    pub interface_id: String,
    pub mac_placeholder: String,
    pub share_placeholder: String,
}
impl Contract {
    pub fn load(path: &str) -> Result<Self> {
        let contract: Self = serde_json::from_slice(&fs::read(path)?)?;
        if contract.version != 1 {
            return Err(format!(
                "unsupported workspace contract version {}",
                contract.version
            )
            .into());
        }
        for name in [
            &contract.auth.directory,
            &contract.auth.image,
            &contract.auth.host_key,
            &contract.auth.client_public_key,
        ] {
            if name.is_empty()
                || name.starts_with('.')
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            {
                return Err(format!("invalid auth path component: {name:?}").into());
            }
        }
        if contract.ssh_port == 0 || contract.auth.size_mib == 0 {
            return Err("invalid port or auth image size".into());
        }
        Ok(contract)
    }
}
