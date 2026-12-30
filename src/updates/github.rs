//! Asks GitHub for the latest release. Nothing but the name and version of
//! this program is sent.

use std::time::Duration;

use reqwest::{Client, StatusCode, header::ACCEPT};
use serde::Deserialize;

use super::{Release, Version};

const LATEST: &str = "https://api.github.com/repos/jw-star/shelldeck/releases/latest";
const PAGES: &str = "https://github.com/jw-star/shelldeck/releases/tag";
const PATIENCE: Duration = Duration::from_secs(20);
/// Far more than notes need.
const LONGEST_ANSWER: usize = 256 * 1024;
/// How to install it follows in the notes, which is known here.
const END_OF_NEWS: &str = "\n## 下载和启动";

#[derive(Deserialize)]
struct Answer {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
}

/// Made here, so that an answer cannot lead anywhere else.
pub fn page(version: Version) -> String {
    format!("{PAGES}/v{version}")
}

/// Another address to ask, for tests by hand. Not in released programs.
fn address() -> String {
    let other = std::env::var("SHELLDECK_UPDATES_URL").ok().filter(|_| cfg!(debug_assertions));
    other.unwrap_or_else(|| LATEST.into())
}

/// The error is for the user.
pub async fn latest() -> Result<Release, String> {
    let client = Client::builder()
        .user_agent(concat!("ShellDeck/", env!("CARGO_PKG_VERSION")))
        .timeout(PATIENCE)
        .build()
        .map_err(|error| error.to_string())?;
    let request = client.get(address()).header(ACCEPT, "application/vnd.github+json");
    let mut response = request.send().await.map_err(|error| reason(&error))?;
    match response.status() {
        StatusCode::OK => {}
        // Many people behind one address share its limit.
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            return Err("GitHub 暂时限制了查询次数，请过一小时再试".into());
        }
        status => return Err(format!("GitHub 返回了错误 {}", status.as_u16())),
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| reason(&error))? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > LONGEST_ANSWER {
            return Err("GitHub 返回的内容太长".into());
        }
    }
    parse(&bytes)
}

fn reason(error: &reqwest::Error) -> String {
    if error.is_timeout() { "连接 GitHub 超时" } else { "连不上 GitHub，请检查网络或代理" }.into()
}

fn parse(bytes: &[u8]) -> Result<Release, String> {
    let answer: Answer =
        serde_json::from_slice(bytes).map_err(|_| "看不懂 GitHub 返回的内容".to_owned())?;
    let notes = answer.body.unwrap_or_default().replace("\r\n", "\n");
    let news = notes.split(END_OF_NEWS).next().unwrap_or_default().trim();
    Ok(Release { version: answer.tag_name.parse()?, notes: news.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_has_a_version_and_what_is_new() {
        let answer = r###"{"tag_name":"v0.8.2","html_url":"https://example.com/other",
            "body":"新功能\r\n\r\n- 一\r\n\r\n## 下载和启动\r\n\r\n拖进应用程序","assets":[]}"###;
        let release = parse(answer.as_bytes()).unwrap();
        assert_eq!(release.notes, "新功能\n\n- 一");
        assert_eq!(release.page(), "https://github.com/jw-star/shelldeck/releases/tag/v0.8.2");
        assert_eq!(parse(br#"{"tag_name":"v1.0.0","body":null}"#).unwrap().notes, "");
    }

    #[test]
    fn other_answers_are_errors() {
        for answer in ["", "<html>", "{}", r#"{"tag_name":"latest"}"#, r#"{"tag_name":"v1/../../x"}"#] {
            assert!(parse(answer.as_bytes()).is_err(), "{answer}");
        }
    }
}
