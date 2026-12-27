//! Gives the Windows program its icon and version details.

fn main() {
    println!("cargo:rerun-if-changed=assets/shelldeck.rc");
    println!("cargo:rerun-if-changed=assets/ShellDeck.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let number = |part: &str| std::env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap_or_default();
    let version = format!("VERSION_NUMBERS={},{},{},0", number("MAJOR"), number("MINOR"), number("PATCH"));
    let text = format!("VERSION_TEXT=\"{}\"", env!("CARGO_PKG_VERSION"));
    embed_resource::compile("assets/shelldeck.rc", [version, text]).manifest_optional().unwrap();
}
