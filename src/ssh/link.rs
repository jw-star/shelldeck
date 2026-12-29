//! How a connection sits out a slow or interrupted network.

use std::{
    io,
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
    task::{Context, Poll},
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
    time::Instant,
};

/// Asked for an answer whenever the server has been silent for this long. It
/// also keeps routers from dropping an idle connection.
pub const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
/// This many unanswered ones are fine.
pub const KEEPALIVE_MAX: usize = 19;
/// Silence after which the connection counts as lost.
pub const PATIENCE: Duration = KEEPALIVE_INTERVAL.saturating_mul(KEEPALIVE_MAX as u32 + 1);
/// Silence worth telling the user about: a question was sent and not answered.
const WORRYING: Duration = Duration::from_secs(20);

/// When the server was last heard.
#[derive(Clone, Debug)]
pub struct Heard(Arc<Mutex<Instant>>);

impl Heard {
    fn now() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    fn update(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    /// How long the server has been silent, if that is not normal.
    pub fn silence(&self) -> Option<Duration> {
        let silence = self.0.lock().unwrap_or_else(PoisonError::into_inner).elapsed();
        (silence >= WORRYING).then_some(silence)
    }
}

/// A socket that notes when something arrives.
pub struct Link<S> {
    socket: S,
    heard: Heard,
}

impl<S> Link<S> {
    pub fn new(socket: S) -> (Self, Heard) {
        let heard = Heard::now();
        (Self { socket, heard: heard.clone() }, heard)
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Link<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buffer.filled().len();
        let read = Pin::new(&mut self.socket).poll_read(cx, buffer);
        if buffer.filled().len() > before {
            self.heard.update();
        }
        read
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Link<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.socket).poll_write(cx, data)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_shutdown(cx)
    }
}

/// Windows gives up on unconfirmed data after a few tries, long before we do.
#[cfg(windows)]
pub fn be_patient(socket: &TcpStream) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket as _;
    use windows_sys::Win32::Networking::WinSock::{IPPROTO_TCP, TCP_MAXRT, setsockopt};

    let seconds = PATIENCE.as_secs() as u32;
    // SAFETY: the socket is open for as long as it is borrowed, and the value
    // is a live u32 of the size given.
    let result = unsafe {
        setsockopt(
            socket.as_raw_socket() as usize,
            IPPROTO_TCP,
            TCP_MAXRT,
            (&raw const seconds).cast(),
            size_of::<u32>() as i32,
        )
    };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// macOS and Linux keep trying for minutes on their own.
#[cfg(not(windows))]
pub fn be_patient(_: &TcpStream) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn only_what_arrives_ends_the_silence() {
        let (near, mut far) = tokio::io::duplex(64);
        let (mut link, heard) = Link::new(near);
        tokio::time::advance(KEEPALIVE_INTERVAL).await;
        assert_eq!(heard.silence(), None, "an idle server is not a silent one");

        tokio::time::advance(KEEPALIVE_INTERVAL).await;
        link.write_all(b"are you there").await.unwrap();
        assert_eq!(heard.silence(), Some(2 * KEEPALIVE_INTERVAL));

        far.write_all(b"yes").await.unwrap();
        link.read_exact(&mut [0; 3]).await.unwrap();
        assert_eq!(heard.silence(), None);
    }

    #[test]
    fn a_connection_survives_minutes_of_silence() {
        assert_eq!(PATIENCE, Duration::from_secs(300));
        assert!(WORRYING > KEEPALIVE_INTERVAL);
    }

    #[tokio::test]
    async fn the_system_accepts_the_setting() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
        be_patient(&socket).unwrap();
    }
}
