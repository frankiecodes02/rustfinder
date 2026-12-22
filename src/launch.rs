//! Handing files and web searches over to other programs.

use std::{io, path::Path};

pub fn open_file(path: &Path) -> io::Result<()> {
    open::that_detached(path)
}

/// Show the file in the file manager, selected where that is supported.
#[cfg(windows)]
pub fn reveal(path: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    // Explorer parses its own command line and wants the quotes exactly here.
    // Windows file names cannot contain a quote themselves.
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map(drop)
}

#[cfg(not(windows))]
pub fn reveal(path: &Path) -> io::Result<()> {
    open::that_detached(path.parent().unwrap_or(path))
}

/// Search Google in the default browser.
pub fn google(prompt: &str) -> io::Result<()> {
    open::that_detached(google_url(prompt))
}

fn google_url(prompt: &str) -> String {
    let mut url = String::from("https://www.google.com/search?q=");
    for byte in prompt.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                url.push(byte as char)
            }
            b' ' => url.push('+'),
            _ => url.push_str(&format!("%{byte:02X}")),
        }
    }
    url
}

#[cfg(test)]
mod tests {
    #[test]
    fn escapes_everything_that_could_end_the_query() {
        assert_eq!(
            super::google_url("c++ & \"rust\" på 100%"),
            "https://www.google.com/search?q=c%2B%2B+%26+%22rust%22+p%C3%A5+100%25"
        );
    }
}
