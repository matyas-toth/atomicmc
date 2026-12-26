//! Minimal vanilla text components (literal + translatable) encoded as network NBT.
//!
//! Vanilla command feedback is sent as `{"translate": key, "with": [args...]}` so clients render it
//! in their own language. Arguments are themselves components.

use crate::types::PacketWriter;

#[derive(Debug, Clone, PartialEq)]
pub enum Text {
    Literal(String),
    /// Numbers among the arguments of a translation.
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Translate { key: String, args: Vec<Text> },
    /// `{"text": "", "extra": [...]}` — concatenation of child components.
    Concat(Vec<Text>),
    /// Any other component: the NBT fields of its compound, without the end tag.
    Raw { body: Vec<u8>, plain: String },
    /// A component with style fields (their NBT entries).
    Styled(Box<Text>, Vec<u8>),
}

/// What may stand among the arguments of a translation without being a component.
pub trait Arg {
    fn text(self) -> Text;
}

macro_rules! int_args {
    ($($t:ty)*) => {
        $(impl Arg for $t {
            fn text(self) -> Text {
                i32::try_from(self).map_or_else(|_| i64::try_from(self).map_or_else(|_| Text::Literal(self.to_string()), Text::Long), Text::Int)
            }
        }
        impl Arg for &$t {
            fn text(self) -> Text {
                (*self).text()
            }
        })*
    };
}
int_args!(i8 u8 i16 u16 i32 u32 i64 u64 usize);

impl Arg for f32 {
    fn text(self) -> Text {
        Text::Float(self)
    }
}

impl Arg for f64 {
    fn text(self) -> Text {
        Text::Double(self)
    }
}

impl Arg for String {
    fn text(self) -> Text {
        Text::Literal(self)
    }
}

impl Arg for &String {
    fn text(self) -> Text {
        Text::Literal(self.clone())
    }
}

impl Arg for &str {
    fn text(self) -> Text {
        Text::Literal(self.to_string())
    }
}

impl Text {
    pub fn arg(v: impl Arg) -> Self {
        v.text()
    }

    #[inline]
    pub fn lit(s: impl Into<String>) -> Self {
        Text::Literal(s.into())
    }

    #[inline]
    pub fn tr(key: impl Into<String>, args: Vec<Text>) -> Self {
        Text::Translate { key: key.into(), args }
    }

    fn styled(self, field: impl FnOnce(&mut PacketWriter)) -> Self {
        let mut w = PacketWriter::new();
        field(&mut w);
        match self {
            Text::Styled(t, mut b) => {
                b.extend(w.into_bytes());
                Text::Styled(t, b)
            }
            t => Text::Styled(Box::new(t), w.into_bytes()),
        }
    }

    pub fn color(self, c: &str) -> Self {
        self.styled(|w| write_string_tag(w, "color", c))
    }

    /// `bold`, `italic`, `underlined`, ...
    pub fn flag(self, name: &str) -> Self {
        self.styled(|w| {
            w.write_u8(0x01);
            write_name(w, name);
            w.write_u8(1);
        })
    }

    pub fn insertion(self, s: &str) -> Self {
        self.styled(|w| write_string_tag(w, "insertion", s))
    }

    /// `ClickEvent.SuggestCommand`
    pub fn suggest(self, command: &str) -> Self {
        self.styled(|w| {
            w.write_u8(0x0A);
            write_name(w, "click_event");
            write_string_tag(w, "command", command);
            write_string_tag(w, "action", "suggest_command");
            w.write_u8(0);
        })
    }

    /// `ComponentUtils.copyOnClickText`
    pub fn copy_on_click(s: &str) -> Self {
        let t = Text::lit(s).color("green").styled(|w| {
            w.write_u8(0x0A);
            write_name(w, "click_event");
            write_string_tag(w, "value", s);
            write_string_tag(w, "action", "copy_to_clipboard");
            w.write_u8(0);
        });
        Text::tr("chat.square_brackets", vec![t.hover_text(&Text::tr("chat.copy.click", vec![])).insertion(s)])
    }

    /// `HoverEvent.ShowText`
    pub fn hover_text(self, text: &Text) -> Self {
        self.styled(|w| {
            w.write_u8(0x0A);
            write_name(w, "hover_event");
            text.write_field(w, "value");
            write_string_tag(w, "action", "show_text");
            w.write_u8(0);
        })
    }

    /// `MutableComponent.append`, once.
    pub fn append(self, more: Vec<Text>) -> Self {
        self.styled(|w| Self::write_list(w, "extra", &more))
    }

    /// `HoverEvent.ShowEntity`
    pub fn hover_entity(self, kind: &str, uuid: uuid::Uuid, name: &Text) -> Self {
        self.styled(|w| {
            w.write_u8(0x0A);
            write_name(w, "hover_event");
            write_string_tag(w, "id", &format!("minecraft:{kind}"));
            w.write_u8(0x0B);
            write_name(w, "uuid");
            w.write_i32(4);
            w.write_bytes(uuid.as_bytes());
            name.write_field(w, "name");
            write_string_tag(w, "action", "show_entity");
            w.write_u8(0);
        })
    }

    /// `HoverEvent.ShowItem`; `components` is the payload of the component compound, if any.
    pub fn hover_item(self, id: &str, count: i32, components: Option<&[u8]>) -> Self {
        self.styled(|w| {
            w.write_u8(0x0A);
            write_name(w, "hover_event");
            write_string_tag(w, "id", id);
            w.write_u8(0x03);
            write_name(w, "count");
            w.write_i32(count);
            if let Some(c) = components {
                w.write_u8(0x0A);
                write_name(w, "components");
                w.write_bytes(c);
            }
            write_string_tag(w, "action", "show_item");
            w.write_u8(0);
        })
    }

    /// Plain-text rendering (`key(arg, ...)` for translatables) for logs/console.
    pub fn to_plain(&self) -> String {
        match self {
            Text::Literal(s) => s.clone(),
            Text::Int(v) => v.to_string(),
            Text::Long(v) => v.to_string(),
            Text::Float(v) => format!("{v:?}"),
            Text::Double(v) => format!("{v:?}"),
            Text::Translate { key, args } if args.is_empty() => key.clone(),
            Text::Translate { key, args } => {
                let a: Vec<String> = args.iter().map(Text::to_plain).collect();
                format!("{key}({})", a.join(", "))
            }
            Text::Concat(parts) => parts.iter().map(Text::to_plain).collect(),
            Text::Raw { plain, .. } => plain.clone(),
            Text::Styled(t, _) => t.to_plain(),
        }
    }

    /// Write as an unnamed network-NBT root tag.
    pub fn write_nbt(&self, w: &mut PacketWriter) {
        if let Text::Literal(s) = self {
            w.write_u8(0x08);
            return write_string(w, s);
        }
        w.write_u8(0x0A);
        self.write_compound_body(w);
    }

    /// As a named entry of a compound.
    fn write_field(&self, w: &mut PacketWriter, name: &str) {
        if let Text::Literal(s) = self {
            return write_string_tag(w, name, s);
        }
        w.write_u8(0x0A);
        write_name(w, name);
        self.write_compound_body(w);
    }

    /// The tag type of a bare number.
    fn number(&self) -> Option<u8> {
        Some(match self {
            Text::Int(_) => 0x03,
            Text::Long(_) => 0x04,
            Text::Float(_) => 0x05,
            Text::Double(_) => 0x06,
            _ => return None,
        })
    }

    fn write_number(&self, w: &mut PacketWriter) {
        match self {
            Text::Int(v) => w.write_i32(*v),
            Text::Long(v) => w.write_i64(*v),
            Text::Float(v) => w.write_f32(*v),
            Text::Double(v) => w.write_f64(*v),
            _ => {}
        }
    }

    /// A list of components: strings only when all are plain, else compounds with the plain ones
    /// wrapped (`NbtOps`' mixed lists).
    fn write_list(w: &mut PacketWriter, name: &str, list: &[Text]) {
        w.write_u8(0x09);
        write_name(w, name);
        let plain = list.iter().all(|t| matches!(t, Text::Literal(_)));
        let kind = list.first().and_then(Text::number);
        let numbers = kind.is_some() && list.iter().all(|t| t.number() == kind);
        w.write_u8(if plain {
            0x08
        } else if numbers {
            kind.unwrap_or(0x03)
        } else {
            0x0A
        });
        w.write_i32(list.len() as i32);
        for t in list {
            match t {
                Text::Literal(s) if plain => write_string(w, s),
                Text::Literal(s) => {
                    write_string_tag(w, "", s);
                    w.write_u8(0);
                }
                t if numbers => t.write_number(w),
                t if t.number().is_some() => {
                    w.write_u8(t.number().unwrap_or(0x03));
                    write_name(w, "");
                    t.write_number(w);
                    w.write_u8(0);
                }
                t => t.write_compound_body(w),
            }
        }
    }

    fn write_fields(&self, w: &mut PacketWriter) {
        match self {
            Text::Literal(s) => {
                write_string_tag(w, "text", s);
            }
            Text::Int(_) | Text::Long(_) | Text::Float(_) | Text::Double(_) => write_string_tag(w, "text", &self.to_plain()),
            Text::Styled(t, style) => {
                t.write_fields(w);
                w.write_bytes(style);
            }
            Text::Raw { body, .. } => w.write_bytes(body),
            Text::Translate { key, args } => {
                write_string_tag(w, "translate", key);
                if !args.is_empty() {
                    Self::write_list(w, "with", args);
                }
            }
            Text::Concat(parts) => {
                write_string_tag(w, "text", "");
                if !parts.is_empty() {
                    Self::write_list(w, "extra", parts);
                }
            }
        }
    }

    fn write_compound_body(&self, w: &mut PacketWriter) {
        self.write_fields(w);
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
    write_string(w, value);
}

fn write_string(w: &mut PacketWriter, value: &str) {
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
