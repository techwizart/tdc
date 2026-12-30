//! The way to the host of a target, and who may get the shared token.
use super::{Project, config, read_file};
use crate::client::{Client, PROFILES, Profile};
use crate::diag::Res;
use crate::mcp::{Endpoint, Http, Mcp, Process};
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;

/// Settings of the person, outside every project.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct UserHosts {
    host: Vec<UserHost>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UserHost {
    url: String,
    token_env: String,
}

fn user_hosts() -> Res<PathBuf> {
    let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = set("XDG_CONFIG_HOME").or_else(|| Some(set("HOME")?.join(".config"))).ok_or_else(|| config("HOME is not set"))?;
    Ok(base.join("tdl/hosts.toml"))
}

impl Project {
    /// Reads the shared token. For a LAN host a file of the user must tie the variable to the address, so that a
    /// project from elsewhere cannot send a secret of its choice to an address of its choice.
    fn token(&self, url: &str, var: &str) -> Res<String> {
        let name_ok =
            var.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && var.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !name_ok {
            return Err(config(format!("token_env {var:?} is not the name of an environment variable")));
        }
        if !Endpoint::parse(url)?.is_loopback() {
            let p = user_hosts()?;
            let need = format!("[[host]]\nurl = {url:?}\ntoken_env = {var:?}");
            if let (Ok(a), Ok(b)) = (p.canonicalize(), self.dir.canonicalize())
                && a.starts_with(b)
            {
                return Err(config(format!("{} lies inside the project; keep it with your user settings", p.display())));
            }
            let known: UserHosts = if p.is_file() {
                toml::from_str(&read_file(&p)?).map_err(|e| config(format!("{}: {e}", p.display())))?
            } else {
                UserHosts::default()
            };
            if !known.host.iter().any(|h| h.url == url && h.token_env == var) {
                return Err(config(format!("sending {var} to {url} is not confirmed; add this to {}:\n{need}", p.display())));
            }
        }
        match std::env::var(var) {
            Ok(t) if !t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic()) => Ok(t),
            Ok(_) => Err(config(format!("environment variable {var} is empty or has characters that a header cannot carry"))),
            Err(_) => Err(config(format!("environment variable {var} is not set"))),
        }
    }

    /// Connects to the configured host. `tdl` as a command means this executable.
    pub fn connect(&self) -> Res<Client> {
        let h = self
            .info()
            .host
            .as_ref()
            .ok_or_else(|| config(format!("target `{}` has no [target.{}.host] section", self.name, self.name)))?;
        let profile = match h.profile.as_str() {
            p if PROFILES.contains(&p) => Profile::named(p)?,
            p => Profile::named(&self.dir.join(p).display().to_string())?,
        };
        let timeout = Duration::from_millis(h.timeout_ms);
        let mcp = match (&h.url, h.command.first()) {
            (Some(u), None) => {
                let token = h.token_env.as_ref().map(|v| self.token(u, v)).transpose()?;
                Mcp::connect(Box::new(Http::new(u, token, timeout)?))?
            }
            (None, Some(c)) => {
                let mut command = h.command.clone();
                if c == "tdl" {
                    command[0] = std::env::current_exe().map_err(|e| config(e.to_string()))?.display().to_string();
                }
                Mcp::connect(Box::new(Process::spawn(&command, &self.dir, timeout)?))?
            }
            _ => return Err(config("a host needs either `command` or `url`")),
        };
        Client::connect(mcp, profile)
    }
}

/// Connects to a bridge without a project. A token goes only to an address that the person has listed.
pub fn connect_to(url: &str) -> Res<Client> {
    let p = user_hosts()?;
    let known: UserHosts = if p.is_file() {
        toml::from_str(&read_file(&p)?).map_err(|e| config(format!("{}: {e}", p.display())))?
    } else {
        UserHosts::default()
    };
    let var = known.host.into_iter().find(|h| h.url == url).map(|h| h.token_env);
    let token = var.map(|v| std::env::var(&v).map_err(|_| config(format!("environment variable {v} is not set")))).transpose()?;
    Client::connect(Mcp::connect(Box::new(Http::new(url, token, Duration::from_secs(60))?))?, Profile::named("touchdesigner")?)
}
