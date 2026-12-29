//! Connecting: host key confirmation, then authentication.

use std::{fmt, io, net::IpAddr, path::PathBuf, sync::Arc, time::Duration};

use futures::channel::{mpsc, oneshot};
use russh::{
    MethodKind, MethodSet,
    client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse},
    keys::{self, PrivateKey, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate},
};
use tokio::net::TcpStream;

use super::{
    hostkeys::{HostKeyStore, Verdict, fingerprint},
    link::{self, Heard, Link},
    proxy::{Proxy, ProxyError},
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_SECRET_ATTEMPTS: usize = 3;

/// A password or passphrase. Never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(…)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthMethod {
    Password,
    KeyFile(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: AuthMethod,
    /// Saved password or key passphrase, tried before asking.
    pub secret: Option<Secret>,
    pub proxy: Option<Proxy>,
}

/// A question only the user can answer. Dropping `reply` counts as "no".
#[derive(Debug)]
pub enum Prompt {
    HostKey(HostKeyPrompt),
    Secret(SecretPrompt),
}

#[derive(Debug)]
pub struct HostKeyPrompt {
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    pub reply: oneshot::Sender<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretKind {
    Password,
    Passphrase,
}

#[derive(Debug)]
pub struct SecretPrompt {
    pub kind: SecretKind,
    /// Set when an earlier secret was refused.
    pub retry: bool,
    pub reply: oneshot::Sender<Secret>,
}

#[derive(Debug)]
pub enum ConnectError {
    Unreachable(io::Error),
    Proxy(ProxyError),
    TimedOut,
    HostKeyChanged {
        host: String,
        port: u16,
        known: Vec<String>,
        offered: String,
    },
    HostKeyStore(io::Error),
    Cancelled,
    KeyFile(keys::Error),
    Refused { offered: Vec<String> },
    Ssh(russh::Error),
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(error) => write!(f, "无法连接服务器：{error}"),
            Self::Proxy(error) => write!(f, "{error}"),
            Self::TimedOut => write!(f, "连接超时，请检查地址和端口"),
            Self::HostKeyChanged { host, port, .. } => {
                write!(f, "{host}:{port} 的主机指纹与记录不符，已拦截连接")
            }
            Self::HostKeyStore(error) => write!(f, "无法读写主机指纹记录：{error}"),
            Self::Cancelled => write!(f, "已取消连接"),
            Self::KeyFile(error) => write!(f, "无法读取私钥：{error}"),
            Self::Refused { offered } if offered.is_empty() => write!(f, "身份验证失败"),
            Self::Refused { offered } => {
                write!(f, "身份验证失败，服务器接受的方式：{}", offered.join("、"))
            }
            Self::Ssh(error) => write!(f, "SSH 错误：{error}"),
        }
    }
}

impl std::error::Error for ConnectError {}

impl From<russh::Error> for ConnectError {
    fn from(error: russh::Error) -> Self {
        Self::Ssh(error)
    }
}

pub struct Handler {
    host: String,
    port: u16,
    hosts: HostKeyStore,
    /// Released after the host key check. The handler lives as long as the
    /// connection, and the UI waits for this channel to close.
    prompts: Option<mpsc::UnboundedSender<Prompt>>,
}

impl client::Handler for Handler {
    type Error = ConnectError;

    async fn check_server_key(
        &mut self,
        presented: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let prompts = self.prompts.take();
        // We have no CA list, so a certificate is judged by the key it holds.
        let key = match presented {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(certificate) => {
                PublicKey::from(certificate.public_key().clone())
            }
        };
        let verdict = self
            .hosts
            .check(&self.host, self.port, &key)
            .map_err(ConnectError::HostKeyStore)?;
        match verdict {
            Verdict::Trusted => Ok(true),
            Verdict::Changed { known } => Err(ConnectError::HostKeyChanged {
                host: self.host.clone(),
                port: self.port,
                known,
                offered: fingerprint(&key),
            }),
            Verdict::Unknown => {
                let prompts = prompts.ok_or(ConnectError::Cancelled)?;
                let (reply, answer) = oneshot::channel();
                ask(
                    &prompts,
                    Prompt::HostKey(HostKeyPrompt {
                        host: self.host.clone(),
                        port: self.port,
                        algorithm: key.algorithm().to_string(),
                        fingerprint: fingerprint(&key),
                        reply,
                    }),
                )?;
                if !answer.await.unwrap_or(false) {
                    return Err(ConnectError::Cancelled);
                }
                self.hosts
                    .trust(&self.host, self.port, &key)
                    .map_err(ConnectError::HostKeyStore)?;
                Ok(true)
            }
        }
    }
}

fn ask(prompts: &mpsc::UnboundedSender<Prompt>, prompt: Prompt) -> Result<(), ConnectError> {
    prompts.unbounded_send(prompt).map_err(|_| ConnectError::Cancelled)
}

/// One authenticated connection. Shell, monitor and SFTP each open their own
/// channel on it.
#[derive(Clone)]
pub struct Session {
    pub(super) handle: Arc<Handle<Handler>>,
    /// The secret that worked, if one was needed.
    pub secret: Option<Secret>,
    pub address: ServerAddress,
    heard: Heard,
}

/// Where the server is, as far as we can tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerAddress {
    Ip(IpAddr),
    /// Only the proxy knows the address behind this name.
    Name(String),
}

impl Session {
    /// How long the server has been silent, if that is not normal. The
    /// connection goes on by itself once the network is back.
    pub fn silence(&self) -> Option<Duration> {
        self.heard.silence()
    }

    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    pub async fn disconnect(&self) {
        // Failing here means the connection is already gone.
        let _ = self
            .handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
    }
}

pub async fn connect(
    target: Target,
    hosts: HostKeyStore,
    prompts: mpsc::UnboundedSender<Prompt>,
) -> Result<Session, ConnectError> {
    let config = Arc::new(client_config(&target, &hosts)?);
    let (socket, address) = open_socket(&target).await?;
    let (socket, heard) = Link::new(socket);
    let handler = Handler {
        host: target.host.clone(),
        port: target.port,
        hosts,
        prompts: Some(prompts.clone()),
    };
    let mut handle = client::connect_stream(config, socket, handler)
        .await
        .map_err(|error| blame_proxy(error, target.proxy.is_some()))?;
    let secret = match &target.auth {
        AuthMethod::Password => login_with_password(&mut handle, &target, &prompts).await?,
        AuthMethod::KeyFile(path) => {
            login_with_key(&mut handle, &target, path.clone(), &prompts).await?
        }
    };
    Ok(Session { handle: Arc::new(handle), secret, address, heard })
}

/// A proxy that gives up after saying yes looks like a server that hangs up.
fn blame_proxy(error: ConnectError, has_proxy: bool) -> ConnectError {
    match error {
        ConnectError::Ssh(russh::Error::Disconnect | russh::Error::HUP | russh::Error::IO(_))
            if has_proxy =>
        {
            ConnectError::Proxy(ProxyError::Dropped)
        }
        error => error,
    }
}

async fn open_socket(target: &Target) -> Result<(TcpStream, ServerAddress), ConnectError> {
    let (socket, address) = match &target.proxy {
        Some(proxy) => {
            let socket =
                proxy.connect(&target.host, target.port).await.map_err(ConnectError::Proxy)?;
            let address = match target.host.parse() {
                Ok(ip) => ServerAddress::Ip(ip),
                Err(_) => ServerAddress::Name(target.host.clone()),
            };
            (socket, address)
        }
        None => {
            let address = (target.host.as_str(), target.port);
            let socket = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(address))
                .await
                .map_err(|_| ConnectError::TimedOut)?
                .map_err(ConnectError::Unreachable)?;
            let ip = socket.peer_addr().map_err(ConnectError::Unreachable)?.ip();
            (socket, ServerAddress::Ip(ip.to_canonical()))
        }
    };
    socket.set_nodelay(true).map_err(ConnectError::Unreachable)?;
    link::be_patient(&socket).map_err(ConnectError::Unreachable)?;
    Ok((socket, address))
}

fn client_config(target: &Target, hosts: &HostKeyStore) -> Result<client::Config, ConnectError> {
    let known = hosts
        .known_keys(&target.host, target.port)
        .map_err(ConnectError::HostKeyStore)?;
    let mut config = client::Config::default();
    config.keepalive_interval = Some(link::KEEPALIVE_INTERVAL);
    config.keepalive_max = link::KEEPALIVE_MAX;
    // Ask first for the key type on record, so a server that holds several
    // keys keeps presenting the one the user confirmed.
    let mut order = config.preferred.key.to_vec();
    order.sort_by_key(|algorithm| {
        !known.iter().any(|key| same_key_type(&key.algorithm(), algorithm))
    });
    config.preferred.key = order.into();
    Ok(config)
}

/// RSA keys are recorded as `ssh-rsa` but negotiated with a hash.
fn same_key_type(recorded: &keys::Algorithm, offered: &keys::Algorithm) -> bool {
    recorded == offered || (recorded.clone().is_rsa() && offered.clone().is_rsa())
}

async fn login_with_password(
    handle: &mut Handle<Handler>,
    target: &Target,
    prompts: &mpsc::UnboundedSender<Prompt>,
) -> Result<Option<Secret>, ConnectError> {
    // Also tells us which methods the server takes.
    let mut methods = match handle.authenticate_none(&target.user).await? {
        AuthResult::Success => return Ok(None),
        AuthResult::Failure { remaining_methods, .. } => remaining_methods,
    };
    let mut saved = target.secret.clone();
    for attempt in 0..MAX_SECRET_ATTEMPTS {
        if !methods.contains(&MethodKind::Password)
            && !methods.contains(&MethodKind::KeyboardInteractive)
        {
            return Err(refused(&methods));
        }
        let secret = match saved.take() {
            Some(secret) => secret,
            None => ask_secret(prompts, SecretKind::Password, attempt > 0).await?,
        };
        match try_password(handle, &target.user, &secret, &methods).await? {
            AuthResult::Success => return Ok(Some(secret)),
            AuthResult::Failure { remaining_methods, .. } => methods = remaining_methods,
        }
    }
    Err(refused(&methods))
}

async fn try_password(
    handle: &mut Handle<Handler>,
    user: &str,
    secret: &Secret,
    methods: &MethodSet,
) -> Result<AuthResult, ConnectError> {
    if methods.contains(&MethodKind::Password) {
        return Ok(handle.authenticate_password(user, secret.expose()).await?);
    }
    // Servers that only do PAM ask for the password as an interactive question.
    let mut response = handle.authenticate_keyboard_interactive_start(user, None).await?;
    let mut answered = false;
    loop {
        match response {
            KeyboardInteractiveAuthResponse::Success => return Ok(AuthResult::Success),
            KeyboardInteractiveAuthResponse::Failure { remaining_methods, partial_success } => {
                return Ok(AuthResult::Failure { remaining_methods, partial_success });
            }
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                // Send the password once, to a single hidden question. Anything
                // else (a one-time code, say) must not receive it.
                let is_password = !answered && prompts.len() == 1 && !prompts[0].echo;
                if !prompts.is_empty() && !is_password {
                    return Err(refused(methods));
                }
                let answers = prompts.iter().map(|_| secret.expose().to_owned()).collect();
                answered |= is_password;
                response = handle.authenticate_keyboard_interactive_respond(answers).await?;
            }
        }
    }
}

async fn login_with_key(
    handle: &mut Handle<Handler>,
    target: &Target,
    path: PathBuf,
    prompts: &mpsc::UnboundedSender<Prompt>,
) -> Result<Option<Secret>, ConnectError> {
    let (key, secret) = load_key(path, target.secret.clone(), prompts).await?;
    let hash = if key.algorithm().is_rsa() {
        handle.best_supported_rsa_hash().await?.flatten()
    } else {
        None
    };
    let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
    match handle.authenticate_publickey(&target.user, key).await? {
        AuthResult::Success => Ok(secret),
        AuthResult::Failure { remaining_methods, .. } => Err(refused(&remaining_methods)),
    }
}

async fn load_key(
    path: PathBuf,
    mut saved: Option<Secret>,
    prompts: &mpsc::UnboundedSender<Prompt>,
) -> Result<(PrivateKey, Option<Secret>), ConnectError> {
    match read_key(path.clone(), None).await {
        Ok(key) => return Ok((key, None)),
        Err(keys::Error::KeyIsEncrypted) => {}
        Err(error) => return Err(ConnectError::KeyFile(error)),
    }
    let mut attempt = 0;
    loop {
        let secret = match saved.take() {
            Some(secret) => secret,
            None => ask_secret(prompts, SecretKind::Passphrase, attempt > 0).await?,
        };
        match read_key(path.clone(), Some(secret.clone())).await {
            Ok(key) => return Ok((key, Some(secret))),
            Err(error) if attempt + 1 >= MAX_SECRET_ATTEMPTS => {
                return Err(ConnectError::KeyFile(error));
            }
            Err(_) => attempt += 1,
        }
    }
}

/// Key derivation is slow on purpose, so it stays off the async workers.
async fn read_key(path: PathBuf, secret: Option<Secret>) -> Result<PrivateKey, keys::Error> {
    tokio::task::spawn_blocking(move || {
        keys::load_secret_key(path, secret.as_ref().map(Secret::expose))
    })
    .await
    .map_err(|error| keys::Error::IO(io::Error::other(error)))?
}

async fn ask_secret(
    prompts: &mpsc::UnboundedSender<Prompt>,
    kind: SecretKind,
    retry: bool,
) -> Result<Secret, ConnectError> {
    let (reply, answer) = oneshot::channel();
    ask(prompts, Prompt::Secret(SecretPrompt { kind, retry, reply }))?;
    answer.await.map_err(|_| ConnectError::Cancelled)
}

fn refused(methods: &MethodSet) -> ConnectError {
    ConnectError::Refused {
        offered: methods.iter().map(|method| <&str>::from(method).to_owned()).collect(),
    }
}
