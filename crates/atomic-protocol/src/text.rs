//! Minimal vanilla text components (literal + translatable) encoded as network NBT.
//!
//! Vanilla command feedback is sent as `{"translate": key, "with": [args...]}` so clients render it
//! in their own language. Arguments are themselves components.

use crate::types::PacketWriter;

#[derive(Debug, Clone, PartialEq)]
pub enum Text {
    Literal(String),
    Translate { key: String, args: Vec<Text> },
    /// `{"text": "", "extra": [...]}` — concatenation of child components.
    Concat(Vec<Text>),
    /// Any other component: the NBT fields of its compound, without the end tag.
    Raw { body: Vec<u8>, plain: String },
}

impl Text {
    #[inline]
    pub fn lit(s: impl Into<String>) -> Self {
        Text::Literal(s.into())
    }

    #[inline]
    pub fn tr(key: impl Into<String>, args: Vec<Text>) -> Self {
        Text::Translate { key: key.into(), args }
    }

    /// Plain-text rendering (`key(arg, ...)` for translatables) for logs/console.
    pub fn to_plain(&self) -> String {
        match self {
            Text::Literal(s) => s.clone(),
            Text::Translate { key, args } if args.is_empty() => key.clone(),
            Text::Translate { key, args } => {
                let a: Vec<String> = args.iter().map(Text::to_plain).collect();
                format!("{key}({})", a.join(", "))
            }
            Text::Concat(parts) => parts.iter().map(Text::to_plain).collect(),
            Text::Raw { plain, .. } => plain.clone(),
        }
    }

    /// Write as an unnamed network-NBT root compound.
    pub fn write_nbt(&self, w: &mut PacketWriter) {
        w.write_u8(0x0A);
        self.write_compound_body(w);
    }

    fn write_compound_body(&self, w: &mut PacketWriter) {
        match self {
            Text::Literal(s) => {
                write_string_tag(w, "text", s);
            }
            Text::Raw { body, .. } => w.write_bytes(body),
            Text::Translate { key, args } => {
                write_string_tag(w, "translate", key);
                if !args.is_empty() {
                    w.write_u8(0x09); // TAG_List
                    write_name(w, "with");
                    w.write_u8(0x0A); // element type: compound
                    w.write_i32(args.len() as i32);
                    for a in args {
                        a.write_compound_body(w);
                    }
                }
            }
            Text::Concat(parts) => {
                write_string_tag(w, "text", "");
                if !parts.is_empty() {
                    w.write_u8(0x09);
                    write_name(w, "extra");
                    w.write_u8(0x0A);
                    w.write_i32(parts.len() as i32);
                    for a in parts {
                        a.write_compound_body(w);
                    }
                }
            }
        }
        w.write_u8(0x00); // TAG_End
    }
}

fn write_name(w: &mut PacketWriter, name: &str) {
    w.write_u16(name.len() as u16);
    w.write_bytes(name.as_bytes());
}

fn write_string_tag(w: &mut PacketWriter, name: &str, value: &str) {
    w.write_u8(0x08);
    write_name(w, name);
    let mut bytes = java_mutf8(value);
    bytes.truncate(u16::MAX as usize);
    w.write_u16(bytes.len() as u16);
    w.write_bytes(&bytes);
}

/// Java "modified UTF-8": NUL as 0xC0 0x80 and supplementary chars as surrogate pairs.
pub fn java_mutf8(s: &str) -> Vec<u8> {
    if s.bytes().all(|b| b != 0 && b < 0x80) || !s.chars().any(|c| c == '\0' || (c as u32) > 0xFFFF) {
        return s.as_bytes().to_vec();
    }
    let mut out = Vec::with_capacity(s.len() + 8);
    for unit in s.encode_utf16() {
        match unit {
            0x0001..=0x007F => out.push(unit as u8),
            0x0000 | 0x0080..=0x07FF => {
                out.push((0xC0 | ((unit >> 6) & 0x1F)) as u8);
                out.push((0x80 | (unit & 0x3F)) as u8);
            }
            _ => {
                out.push((0xE0 | ((unit >> 12) & 0x0F)) as u8);
                out.push((0x80 | ((unit >> 6) & 0x3F)) as u8);
                out.push((0x80 | (unit & 0x3F)) as u8);
            }
        }
    }
    out
}

impl From<&str> for Text {
    fn from(s: &str) -> Self {
        Text::Literal(s.to_string())
    }
}

impl From<String> for Text {
    fn from(s: String) -> Self {
        Text::Literal(s)
    }
}
