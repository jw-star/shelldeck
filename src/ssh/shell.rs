//! The interactive shell channel.

use russh::ChannelMsg;
use tokio::sync::mpsc;

use super::client::{ConnectError, Session};

const TERM: &str = "xterm-256color";
/// Bounded on purpose: when the UI falls behind, the reader stops, the SSH
/// window fills up and the server pauses instead of us buffering without end.
const OUTPUT_QUEUE: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub columns: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

#[derive(Debug)]
pub enum ShellInput {
    Data(Vec<u8>),
    Resize(GridSize),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ShellOutput {
    Data(Vec<u8>),
    Exited { status: Option<u32> },
    /// The channel ended without the shell exiting.
    Lost,
}

pub type InputSender = mpsc::UnboundedSender<ShellInput>;
pub type OutputReceiver = mpsc::Receiver<ShellOutput>;

impl Session {
    pub async fn open_shell(
        &self,
        size: GridSize,
    ) -> Result<(InputSender, OutputReceiver), ConnectError> {
        let channel = self.handle.channel_open_session().await?;
        channel
            .request_pty(
                false,
                TERM,
                size.columns.into(),
                size.rows.into(),
                u32::from(size.columns) * u32::from(size.cell_width),
                u32::from(size.rows) * u32::from(size.cell_height),
                &[],
            )
            .await?;
        channel.request_shell(false).await?;
        let (mut reader, writer) = channel.split();
        let (input_sender, mut input) = mpsc::unbounded_channel();
        let (output, output_receiver) = mpsc::channel(OUTPUT_QUEUE);

        // Reading and writing are separate tasks so that a full send window
        // cannot stop us from draining output.
        tokio::spawn(async move {
            while let Some(message) = input.recv().await {
                let sent = match message {
                    ShellInput::Data(data) => writer.data_bytes(data).await,
                    ShellInput::Resize(size) => {
                        writer
                            .window_change(
                                size.columns.into(),
                                size.rows.into(),
                                u32::from(size.columns) * u32::from(size.cell_width),
                                u32::from(size.rows) * u32::from(size.cell_height),
                            )
                            .await
                    }
                };
                if sent.is_err() {
                    return;
                }
            }
            // The tab is gone. If the channel is too, there is nothing to close.
            let _ = writer.close().await;
        });

        tokio::spawn(async move {
            let mut exit = None;
            while let Some(message) = reader.wait().await {
                let data = match message {
                    ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => data,
                    ChannelMsg::ExitStatus { exit_status } => {
                        exit = Some(ShellOutput::Exited { status: Some(exit_status) });
                        continue;
                    }
                    ChannelMsg::ExitSignal { .. } => {
                        exit = Some(ShellOutput::Exited { status: None });
                        continue;
                    }
                    ChannelMsg::Close => break,
                    _ => continue,
                };
                if output.send(ShellOutput::Data(data.to_vec())).await.is_err() {
                    return;
                }
            }
            // Nobody listening means the tab was closed first.
            let _ = output.send(exit.unwrap_or(ShellOutput::Lost)).await;
        });
        Ok((input_sender, output_receiver))
    }
}
