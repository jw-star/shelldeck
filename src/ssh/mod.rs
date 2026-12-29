//! SSH on tokio. The UI never touches russh: it spawns work here and reads
//! results from channels.

pub mod client;
pub mod cwd;
pub mod environment;
pub mod history;
pub mod hostkeys;
mod link;
mod local_names;
pub mod ports;
pub mod probe;
pub mod processes;
pub mod proxy;
pub mod sftp;
pub mod shell;
pub mod vitals;

use std::{future::Future, sync::OnceLock};

use futures::channel::oneshot;
use tokio::runtime::{Builder, Runtime};

pub use client::{AuthMethod, ConnectError, HostKeyPrompt, Prompt, SecretPrompt, Session, Target};
pub use shell::{GridSize, ShellInput, ShellOutput};

const WORKER_THREADS: usize = 2;

pub fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(WORKER_THREADS)
            .thread_name("shelldeck-ssh")
            .enable_all()
            .build()
            .expect("the SSH runtime could not start")
    })
}

/// Runs `future` on tokio. The receiver can be awaited from any executor;
/// dropping it cancels the work.
pub fn run<T: Send + 'static>(
    future: impl Future<Output = T> + Send + 'static,
) -> oneshot::Receiver<T> {
    let (mut sender, receiver) = oneshot::channel();
    runtime().spawn(async move {
        let result = tokio::select! {
            result = future => Some(result),
            _ = sender.cancellation() => None,
        };
        if let Some(result) = result {
            // The receiver may be gone by now; nobody is left to tell.
            let _ = sender.send(result);
        }
    });
    receiver
}
