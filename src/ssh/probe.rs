//! Small `sh` loops that print server state over one long-lived exec channel.
//! Nothing is installed. A script prints `@@name` before each section and
//! `@@end` after each sample.

use std::collections::HashMap;

use russh::ChannelMsg;
use tokio::sync::mpsc;

use super::client::{ConnectError, Session};

/// What a table on screen gets, over and over.
#[derive(Debug)]
pub enum Update<T> {
    Rows(Vec<T>),
    /// The server lacks what the script needs.
    Unsupported,
}

const END_MARKER: &str = "@@end";
/// A sample this large is not one of ours; stop instead of buffering it.
const MAX_SAMPLE_BYTES: usize = 8 * 1024 * 1024;

impl Session {
    /// Runs `script` and delivers its samples. The receiver closes when the
    /// script is over; dropping it stops the script.
    pub(super) async fn probe(
        &self,
        script: &'static str,
    ) -> Result<mpsc::Receiver<String>, ConnectError> {
        let mut channel = self.handle.channel_open_session().await?;
        // On stdin, so the login shell does not have to be POSIX and nothing
        // needs quoting.
        channel.exec(false, "sh").await?;
        channel.data_bytes(script).await?;
        channel.eof().await?;
        let (sender, receiver) = mpsc::channel(2);
        tokio::spawn(async move {
            let mut buffer = Vec::new();
            'reading: while buffer.len() <= MAX_SAMPLE_BYTES {
                let message = tokio::select! {
                    message = channel.wait() => message,
                    _ = sender.closed() => break,
                };
                match message {
                    Some(ChannelMsg::Data { data }) => buffer.extend_from_slice(&data),
                    Some(ChannelMsg::Close) | None => break,
                    Some(_) => continue,
                }
                while let Some(sample) = take_sample(&mut buffer) {
                    if sender.send(sample).await.is_err() {
                        break 'reading;
                    }
                }
            }
            // Already closed if the server ended it.
            let _ = channel.close().await;
        });
        Ok(receiver)
    }
}

impl Session {
    /// Turns samples into rows, given the sample before for what has to be
    /// measured over time.
    pub(super) async fn watch_rows<S: Send + 'static, T: Send + 'static>(
        &self,
        script: &'static str,
        parse: fn(&str) -> Option<S>,
        rows: fn(&S, Option<&S>) -> Vec<T>,
    ) -> Result<mpsc::Receiver<Update<T>>, ConnectError> {
        let mut samples = self.probe(script).await?;
        let (sender, receiver) = mpsc::channel(2);
        tokio::spawn(async move {
            let mut previous: Option<S> = None;
            loop {
                let text = tokio::select! {
                    text = samples.recv() => text,
                    _ = sender.closed() => return,
                };
                let Some(text) = text else {
                    return;
                };
                let sample = parse(&text);
                let update = match &sample {
                    Some(sample) => Update::Rows(rows(sample, previous.as_ref())),
                    None => Update::Unsupported,
                };
                if sender.send(update).await.is_err() || sample.is_none() {
                    return;
                }
                previous = sample;
            }
        });
        Ok(receiver)
    }

    /// Runs `script` to its end and returns what it printed.
    pub(super) async fn run_script(&self, script: &[u8]) -> Result<Vec<u8>, ConnectError> {
        let mut channel = self.handle.channel_open_session().await?;
        channel.exec(false, "sh").await?;
        channel.data_bytes(script.to_owned()).await?;
        channel.eof().await?;
        let mut output = Vec::new();
        while let Some(message) = channel.wait().await {
            if let ChannelMsg::Data { data } = message {
                output.extend_from_slice(&data);
                if output.len() > MAX_SAMPLE_BYTES {
                    break;
                }
            }
        }
        Ok(output)
    }
}

/// Removes one finished sample from the front of `buffer`.
fn take_sample(buffer: &mut Vec<u8>) -> Option<String> {
    let marker = format!("\n{END_MARKER}\n").into_bytes();
    let position = buffer.windows(marker.len()).position(|window| window == marker)?;
    let sample = String::from_utf8_lossy(&buffer[..=position]).into_owned();
    buffer.drain(..position + marker.len());
    Some(sample)
}

pub(super) fn sections(text: &str) -> HashMap<&str, Vec<&str>> {
    let mut sections: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut current = None;
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("@@") {
            sections.entry(name).or_default();
            current = Some(name);
        } else if let Some(lines) = current.and_then(|name| sections.get_mut(name)) {
            lines.push(line);
        }
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_are_cut_at_the_marker() {
        let mut buffer = b"@@cpu\na\n@@end\n@@cpu\nb".to_vec();
        assert_eq!(take_sample(&mut buffer).as_deref(), Some("@@cpu\na\n"));
        assert_eq!(take_sample(&mut buffer), None);
        assert_eq!(buffer, b"@@cpu\nb");
    }
}
