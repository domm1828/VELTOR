//! The live async SSH client (plan §4.3). Built on `russh` + `tokio`.
//!
//! This is the network-facing part of the crate. It is exercised against real
//! servers rather than in CI (which has none), but the security decision it
//! makes — the host-key check in [`ClientHandler::check_server_key`] — is the
//! tested logic from [`crate::known_hosts`] and [`crate::verify_host_key`]: a
//! changed key is refused, an unknown key is refused unless the caller opted
//! into trust-on-first-use.
//!
//! Authentication is by private key or SSH agent only; no password is ever
//! stored (plan §9). Key permissions are validated in [`crate::keys`] before a
//! key is read.

use std::sync::{Arc, Mutex};

use russh::client::{self, Handle};
use russh::keys::{PrivateKey, PublicKey, PublicKeyOrCertificate};
use russh::ChannelMsg;

use crate::error::SshError;
use crate::keys::key_for_auth;
use crate::known_hosts::{self, KnownHosts};
use crate::HostKeyVerdict;

/// How to authenticate to the server.
pub enum AuthMethod {
    /// A loaded private key (see [`crate::keys::load_private_key`]). Boxed
    /// because a `PrivateKey` is much larger than the `Agent` variant.
    Key(Box<PrivateKey>),
    /// The running SSH agent's identities.
    Agent,
}

/// The host-key trust policy for a connection.
pub struct HostKeyPolicy {
    /// The parsed `known_hosts` database, if any.
    pub known_hosts: Option<KnownHosts>,
    /// Accept a host not in `known_hosts` (trust on first use) without asking.
    /// Set this only after the user has confirmed the fingerprint.
    pub accept_new: bool,
}

/// What the server presented, recorded for the caller even when rejected.
#[derive(Debug, Clone)]
pub struct SeenHostKey {
    pub fingerprint: String,
    pub verdict: HostKeyVerdict,
}

struct ClientHandler {
    host: String,
    port: u16,
    policy: HostKeyPolicy,
    seen: Arc<Mutex<Option<SeenHostKey>>>,
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key: PublicKey = match server_public_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(cert) => PublicKey::from(cert.public_key().clone()),
        };
        let fingerprint = known_hosts::fingerprint(&key);
        let verdict = match &self.policy.known_hosts {
            Some(kh) => kh.verdict(&self.host, self.port, &key),
            None => HostKeyVerdict::TrustOnFirstUse,
        };
        *self.seen.lock().expect("host-key mutex") = Some(SeenHostKey {
            fingerprint,
            verdict,
        });
        let accept = matches!(verdict, HostKeyVerdict::Known)
            || (matches!(verdict, HostKeyVerdict::TrustOnFirstUse) && self.policy.accept_new);
        Ok(accept)
    }
}

/// A live SSH session: an authenticated connection to a server.
pub struct Session {
    handle: Handle<ClientHandler>,
    user: String,
}

/// The result of running a command over the session.
#[derive(Debug, Clone)]
pub struct ExecOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_status: Option<u32>,
}

/// Connect to `host_name:port` as `user`, verifying the host key against
/// `policy` and authenticating with `auth`.
pub async fn connect(
    host_name: &str,
    port: u16,
    user: &str,
    auth: AuthMethod,
    policy: HostKeyPolicy,
) -> Result<Session, SshError> {
    let config = Arc::new(client::Config::default());
    let seen = Arc::new(Mutex::new(None));
    let handler = ClientHandler {
        host: host_name.to_owned(),
        port,
        policy,
        seen: Arc::clone(&seen),
    };

    let mut handle = match client::connect(config, (host_name, port), handler).await {
        Ok(h) => h,
        Err(e) => {
            // Translate a host-key rejection into a precise error for the UI.
            if let Some(info) = seen.lock().expect("host-key mutex").clone() {
                return Err(match info.verdict {
                    HostKeyVerdict::Changed => SshError::HostKeyChanged {
                        host: host_name.to_owned(),
                    },
                    HostKeyVerdict::TrustOnFirstUse => SshError::UnknownHostKey {
                        host: host_name.to_owned(),
                        fingerprint: info.fingerprint,
                    },
                    HostKeyVerdict::Known => SshError::from(e),
                });
            }
            return Err(SshError::from(e));
        }
    };

    let authenticated = match auth {
        AuthMethod::Key(key) => {
            let result = handle
                .authenticate_publickey(user, key_for_auth(*key))
                .await?;
            result.success()
        }
        AuthMethod::Agent => authenticate_with_agent(&mut handle, user).await?,
    };

    if !authenticated {
        return Err(SshError::AuthenticationFailed);
    }
    Ok(Session {
        handle,
        user: user.to_owned(),
    })
}

/// Try each identity offered by the SSH agent in turn. Agent access over
/// `SSH_AUTH_SOCK` is wired on Unix; on other platforms this returns an error
/// so the caller can fall back to a key.
#[cfg(unix)]
async fn authenticate_with_agent(
    handle: &mut Handle<ClientHandler>,
    user: &str,
) -> Result<bool, SshError> {
    use russh::keys::agent::client::AgentClient;
    use russh::keys::agent::AgentIdentity;

    let mut agent = AgentClient::connect_env()
        .await
        .map_err(|e| SshError::Transport(format!("ssh agent: {e}")))?;
    let identities = agent
        .request_identities()
        .await
        .map_err(|e| SshError::Transport(format!("ssh agent identities: {e}")))?;

    for identity in identities {
        let AgentIdentity::PublicKey { key, .. } = identity else {
            continue; // certificate identities are not offered in this version
        };
        let result = handle
            .authenticate_publickey_with(user, key, None, &mut agent)
            .await
            .map_err(|_| SshError::AuthenticationFailed)?;
        if result.success() {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(not(unix))]
async fn authenticate_with_agent(
    _handle: &mut Handle<ClientHandler>,
    _user: &str,
) -> Result<bool, SshError> {
    Err(SshError::Transport(
        "SSH agent authentication is wired on Unix only; use a key on this platform".to_owned(),
    ))
}

impl Session {
    /// The authenticated user.
    pub fn user(&self) -> &str {
        &self.user
    }

    /// Run `command` to completion, collecting stdout, stderr and exit status.
    /// Read-only use (e.g. the remote metrics collector) relies on this.
    pub async fn exec(&mut self, command: &str) -> Result<ExecOutput, SshError> {
        let mut channel = self.handle.channel_open_session().await?;
        channel.exec(true, command.as_bytes()).await?;

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit_status = None;
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => stdout.extend_from_slice(&data[..]),
                ChannelMsg::ExtendedData { data, .. } => stderr.extend_from_slice(&data[..]),
                ChannelMsg::ExitStatus { exit_status: code } => exit_status = Some(code),
                ChannelMsg::Eof | ChannelMsg::Close => {}
                _ => {}
            }
        }
        Ok(ExecOutput {
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            exit_status,
        })
    }

    /// Open a new session channel (for a subsystem such as SFTP).
    pub async fn open_channel(&self) -> Result<russh::Channel<russh::client::Msg>, SshError> {
        Ok(self.handle.channel_open_session().await?)
    }

    /// Open an interactive remote shell with a PTY of the given size. The
    /// caller bridges the returned channel's byte stream to the terminal UI
    /// (the same multiplexer the local PTY uses).
    pub async fn shell(
        &self,
        cols: u32,
        rows: u32,
    ) -> Result<russh::Channel<russh::client::Msg>, SshError> {
        let channel = self.handle.channel_open_session().await?;
        channel
            .request_pty(false, "xterm-256color", cols, rows, 0, 0, &[])
            .await?;
        channel.request_shell(false).await?;
        Ok(channel)
    }

    /// Close the session.
    pub async fn disconnect(&mut self) {
        let _ = self
            .handle
            .disconnect(russh::Disconnect::ByApplication, "", "")
            .await;
    }
}
