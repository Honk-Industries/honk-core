//! Pictures that go along with a question. They stand in its record, so whatever keeps, copies or
//! deletes a thread does so with them.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Written out as text it is a third longer, which Anthropic takes. Another provider may refuse it.
const LARGEST: u64 = 5_000_000;
/// What one counts for until the provider has counted it, which goes by its size and the model.
pub const TOKENS: u64 = 2000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    pub name: String,
    /// As in `image/png`, by what is in the file and not by its name.
    pub kind: String,
    /// In base64, as every provider wants it.
    pub data: String,
}

fn kind(raw: &[u8]) -> Option<&'static str> {
    match raw {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

impl Picture {
    pub fn read(path: &Path) -> Result<Self, String> {
        let shown = path.display();
        let bad = |e: std::io::Error| format!("the picture {shown}: {e}");
        // Opening a pipe would wait for whoever writes to it.
        if !std::fs::metadata(path).map_err(bad)?.is_file() {
            return Err(format!("the picture {shown} is no file"));
        }
        let mut raw = Vec::new();
        File::open(path).and_then(|f| f.take(LARGEST + 1).read_to_end(&mut raw)).map_err(bad)?;
        let kind = kind(&raw).ok_or(format!("{shown} is no PNG, JPEG, GIF or WebP picture"))?;
        if raw.len() as u64 > LARGEST {
            return Err(format!("the picture {shown} is larger than 5 MB; sips -Z 2000 makes one smaller"));
        }
        let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        Ok(Self { name, kind: kind.into(), data: base64(&raw) })
    }

    /// Of the file, not of the text it is sent as.
    pub fn bytes(&self) -> usize {
        self.data.trim_end_matches('=').len() * 3 / 4
    }

    pub fn url(&self) -> String {
        format!("data:{};base64,{}", self.kind, self.data)
    }

    /// What the model is told before it, so that he can speak of it by its name.
    pub fn label(&self) -> String {
        format!("[picture: {}]", self.name)
    }

    /// For whoever reads events: which one it was, and not all of it.
    pub fn brief(&self) -> Value {
        json!({"name": self.name, "bytes": self.bytes()})
    }
}

fn base64(raw: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(raw.len().div_ceil(3) * 4);
    for three in raw.chunks(3) {
        let n = three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for i in 0..4 {
            out.push(if i <= three.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_written_out_as_providers_read_it() {
        for (raw, text) in
            [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE=")]
        {
            assert_eq!(base64(raw.as_bytes()), text);
            let p = Picture { name: String::new(), kind: String::new(), data: text.into() };
            assert_eq!(p.bytes(), raw.len());
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xfe]), "+//+");
    }
}
