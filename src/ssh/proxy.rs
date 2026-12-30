//! Reaching a server through a SOCKS5 or HTTP proxy.
//!
//! The proxy gets the host name as it is and looks it up itself. It only passes
//! bytes on: the host key is still checked against the server's own name.

use std::{fmt, io, time::Duration};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpStream,
    time::timeout,
};
use tokio_socks::{Error as SocksError, tcp::Socks5Stream};

use super::client::Secret;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Covers the proxy's own attempt to reach the server.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyKind {
    Socks5,
    Http,
}

/// Goes into the settings file, so it holds no password.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyServer {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Proxy {
    pub server: ProxyServer,
    pub password: Option<Secret>,
}

#[derive(Debug)]
pub enum ProxyError {
    Unreachable(io::Error),
    TimedOut,
    BadCredentials,
    /// The proxy works, but does not get us to the server.
    Refused(String),
    /// It hung up without a reason. Some proxies do so when they cannot reach the
    /// server, before or even after saying yes.
    Dropped,
    /// It does not speak the protocol that was chosen.
    Protocol(String),
}

impl fmt::Display for ProxyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(error) => write!(f, "连不上代理：{error}"),
            Self::TimedOut => write!(f, "代理没有及时回应，请检查代理的地址、端口和类型"),
            Self::BadCredentials => write!(f, "代理拒绝了登录，请检查代理的用户名和密码"),
            Self::Refused(reason) => write!(f, "代理连不上服务器：{reason}"),
            Self::Dropped => {
                write!(f, "代理断开了连接：可能是它连不上服务器、规则不允许，或代理类型选错了")
            }
            Self::Protocol(reason) => {
                write!(f, "代理的回应无法识别，请检查代理类型和端口（{reason}）")
            }
        }
    }
}

impl From<io::Error> for ProxyError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe => Self::Dropped,
            _ => Self::Protocol(error.to_string()),
        }
    }
}

impl From<SocksError> for ProxyError {
    fn from(error: SocksError) -> Self {
        let refused = |reason: &str| Self::Refused(reason.to_owned());
        match error {
            SocksError::PasswordAuthFailure(_)
            | SocksError::NoAcceptableAuthMethods
            | SocksError::AuthorizationRequired
            | SocksError::InvalidAuthValues(_) => Self::BadCredentials,
            SocksError::ConnectionNotAllowedByRuleset => refused("代理的规则不允许"),
            SocksError::NetworkUnreachable => refused("网络不可达"),
            SocksError::HostUnreachable => refused("找不到主机"),
            SocksError::ConnectionRefused => refused("服务器拒绝了连接，请检查端口"),
            SocksError::TtlExpired => refused("连接超时"),
            SocksError::GeneralSocksServerFailure => refused("代理没有说明原因"),
            SocksError::Io(error) => error.into(),
            other => Self::Protocol(other.to_string()),
        }
    }
}

impl Proxy {
    /// A connection to `host`, with the proxy in between.
    pub(super) async fn connect(&self, host: &str, port: u16) -> Result<TcpStream, ProxyError> {
        let address = (self.server.host.as_str(), self.server.port);
        let socket = timeout(CONNECT_TIMEOUT, TcpStream::connect(address))
            .await
            .map_err(|_| ProxyError::TimedOut)?
            .map_err(ProxyError::Unreachable)?;
        let handshake = async {
            match self.server.kind {
                ProxyKind::Socks5 => self.socks5(socket, host, port).await,
                ProxyKind::Http => self.http(socket, host, port).await,
            }
        };
        timeout(HANDSHAKE_TIMEOUT, handshake).await.map_err(|_| ProxyError::TimedOut)?
    }

    /// `None` when the proxy wants no login.
    fn login(&self) -> Result<Option<(&str, &str)>, ProxyError> {
        match (&self.server.user, &self.password) {
            (None, _) => Ok(None),
            (Some(user), Some(password)) => Ok(Some((user, password.expose()))),
            (Some(_), None) => Err(ProxyError::BadCredentials),
        }
    }

    async fn socks5(&self, socket: TcpStream, host: &str, port: u16) -> Result<TcpStream, ProxyError> {
        let stream = match self.login()? {
            Some((user, password)) => {
                Socks5Stream::connect_with_password_and_socket(socket, (host, port), user, password)
                    .await?
            }
            None => Socks5Stream::connect_with_socket(socket, (host, port)).await?,
        };
        Ok(stream.into_inner())
    }

    async fn http(&self, mut socket: TcpStream, host: &str, port: u16) -> Result<TcpStream, ProxyError> {
        let request = connect_request(host, port, self.login()?)?;
        socket.write_all(request.as_bytes()).await?;
        let mut response = Vec::new();
        // One byte at a time: what follows the empty line is the server's.
        while !response.ends_with(b"\r\n\r\n") {
            if response.len() >= MAX_RESPONSE_BYTES {
                return Err(ProxyError::Protocol("回应过长".into()));
            }
            response.push(socket.read_u8().await?);
        }
        check_response(&String::from_utf8_lossy(&response))?;
        Ok(socket)
    }
}

fn connect_request(host: &str, port: u16, login: Option<(&str, &str)>) -> Result<String, ProxyError> {
    // Would end the line and start a header of its own.
    if host.contains(|char: char| char.is_control() || char.is_whitespace()) {
        return Err(ProxyError::Refused("主机地址不正确".into()));
    }
    let target = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    let login = login
        .map(|(user, password)| {
            let encoded = BASE64_STANDARD.encode(format!("{user}:{password}"));
            format!("Proxy-Authorization: Basic {encoded}\r\n")
        })
        .unwrap_or_default();
    Ok(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{login}\r\n"))
}

fn check_response(response: &str) -> Result<(), ProxyError> {
    let line = response.lines().next().unwrap_or_default();
    let mut words = line.splitn(3, ' ');
    let version = words.next().unwrap_or_default();
    let status = words.next().and_then(|status| status.parse::<u16>().ok());
    let Some(status) = status.filter(|_| version.starts_with("HTTP/1.")) else {
        return Err(ProxyError::Protocol("不是 HTTP 代理".into()));
    };
    match status {
        200..=299 => Ok(()),
        407 => Err(ProxyError::BadCredentials),
        403 | 405 => Err(ProxyError::Refused(format!("代理不允许访问这个地址或端口（{status}）"))),
        _ => {
            let reason = words.next().unwrap_or_default();
            Err(ProxyError::Refused(format!("{status} {reason}").trim_end().to_owned()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn proxy(kind: ProxyKind, port: u16, login: Option<(&str, &str)>) -> Proxy {
        Proxy {
            server: ProxyServer {
                kind,
                host: "127.0.0.1".into(),
                port,
                user: login.map(|(user, _)| user.to_owned()),
            },
            password: login.map(|(_, password)| Secret::new(password)),
        }
    }

    /// Reads as much as each expected message, then sends its answer.
    async fn scripted(script: Vec<(Vec<u8>, Vec<u8>)>) -> (u16, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            for (expected, answer) in script {
                let mut received = vec![0; expected.len()];
                socket.read_exact(&mut received).await.unwrap();
                assert_eq!(received, expected, "{}", String::from_utf8_lossy(&received));
                socket.write_all(&answer).await.unwrap();
            }
        });
        (port, server)
    }

    async fn banner(mut stream: TcpStream) -> String {
        let mut text = String::new();
        stream.read_to_string(&mut text).await.unwrap();
        text
    }

    #[tokio::test]
    async fn http_leaves_the_name_to_the_proxy_and_loses_nothing_after_the_header() {
        let request = "CONNECT db.internal:2222 HTTP/1.1\r\nHost: db.internal:2222\r\n\
                       Proxy-Authorization: Basic bWU6cDp3\r\n\r\n";
        let answer = "HTTP/1.1 200 Connection established\r\nVia: x\r\n\r\nSSH-2.0-test\r\n";
        let (port, server) = scripted(vec![(request.into(), answer.into())]).await;
        let proxy = proxy(ProxyKind::Http, port, Some(("me", "p:w")));
        let stream = proxy.connect("db.internal", 2222).await.unwrap();
        assert_eq!(banner(stream).await, "SSH-2.0-test\r\n");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn socks5_logs_in_and_leaves_the_name_to_the_proxy() {
        let target = [&[5, 1, 0, 3, 11][..], b"db.internal", &2222_u16.to_be_bytes()].concat();
        let (port, server) = scripted(vec![
            (vec![5, 2, 0, 2], vec![5, 2]),
            (b"\x01\x02me\x02pw".to_vec(), vec![1, 0]),
            (target, [&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0][..], b"SSH-2.0-test\r\n"].concat()),
        ])
        .await;
        let proxy = proxy(ProxyKind::Socks5, port, Some(("me", "pw")));
        let stream = proxy.connect("db.internal", 2222).await.unwrap();
        assert_eq!(banner(stream).await, "SSH-2.0-test\r\n");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_socks5_refusal_blames_the_server_not_the_proxy() {
        let target = [&[5, 1, 0, 3, 1][..], b"a", &22_u16.to_be_bytes()].concat();
        let refusal = vec![5, 5, 0, 1, 0, 0, 0, 0, 0, 0];
        let (port, _) = scripted(vec![(vec![5, 1, 0], vec![5, 0]), (target, refusal)]).await;
        let result = proxy(ProxyKind::Socks5, port, None).connect("a", 22).await;
        assert!(matches!(result, Err(ProxyError::Refused(_))), "{result:?}");
    }

    #[tokio::test]
    async fn an_unreachable_proxy_is_not_mistaken_for_the_server() {
        // Taken but not listening, so that no other test gets the port meanwhile.
        let taken = tokio::net::TcpSocket::new_v4().unwrap();
        taken.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let port = taken.local_addr().unwrap().port();
        let result = proxy(ProxyKind::Socks5, port, None).connect("a", 22).await;
        assert!(matches!(result, Err(ProxyError::Unreachable(_))), "{result:?}");
    }

    #[tokio::test]
    async fn a_missing_password_is_reported_without_asking_the_proxy() {
        let mut proxy = proxy(ProxyKind::Http, 1, Some(("me", "pw")));
        proxy.password = None;
        assert!(matches!(proxy.login(), Err(ProxyError::BadCredentials)));
    }

    #[test]
    fn http_answers_are_told_apart() {
        assert!(check_response("HTTP/1.0 200 OK\r\n\r\n").is_ok());
        let error = |response| check_response(response).unwrap_err();
        assert!(matches!(error("HTTP/1.1 407 Login\r\n\r\n"), ProxyError::BadCredentials));
        assert!(matches!(error("HTTP/1.1 403 No\r\n\r\n"), ProxyError::Refused(_)));
        assert!(matches!(error("HTTP/1.1 502\r\n\r\n"), ProxyError::Refused(_)));
        assert!(matches!(error("SSH-2.0-OpenSSH\r\n\r\n"), ProxyError::Protocol(_)));
    }

    #[test]
    fn a_host_cannot_add_headers() {
        assert!(connect_request("a\r\nX: y", 22, None).is_err());
        assert!(connect_request("fe80::1", 22, None).unwrap().starts_with("CONNECT [fe80::1]:22 "));
    }
}
