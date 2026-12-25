use bytes::{BufMut, Bytes, BytesMut};
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::{Read, Write};
use thiserror::Error;
use uuid::Uuid;

pub const MAX_PACKET_SIZE: usize = 2 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ProtoError {
    #[error("unexpected EOF")]
    Eof,
    #[error("varint too long")]
    VarIntTooLong,
    #[error("packet too large: {0} bytes")]
    PacketTooLarge(usize),
    #[error("invalid utf-8 string")]
    InvalidUtf8,
    #[error("compression error: {0}")]
    Compression(String),
    #[error("invalid data: {0}")]
    InvalidData(String),
}

pub type ProtoResult<T> = Result<T, ProtoError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    #[inline]
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub const fn to_packed(self) -> i64 {
        ((self.x as i64 & 0x3FF_FFFF) << 38)
            | ((self.z as i64 & 0x3FF_FFFF) << 12)
            | (self.y as i64 & 0xFFF)
    }

    #[inline]
    pub const fn from_packed(val: i64) -> Self {
        let x = (val >> 38) as i32;
        let y = ((val << 52) >> 52) as i32;
        let z = ((val << 26) >> 38) as i32;
        Self { x, y, z }
    }

    #[inline]
    pub const fn offset_face(self, face: i32) -> Self {
        match face {
            0 => Self::new(self.x, self.y - 1, self.z),
            1 => Self::new(self.x, self.y + 1, self.z),
            2 => Self::new(self.x, self.y, self.z - 1),
            3 => Self::new(self.x, self.y, self.z + 1),
            4 => Self::new(self.x - 1, self.y, self.z),
            5 => Self::new(self.x + 1, self.y, self.z),
            _ => self,
        }
    }
}

#[inline]
pub fn varint_len(val: i32) -> usize {
    let mut v = val as u32;
    let mut len = 1;
    while v >= 0x80 {
        v >>= 7;
        len += 1;
    }
    len
}

#[inline]
pub fn write_varint(buf: &mut BytesMut, val: i32) {
    let mut v = val as u32;
    loop {
        let mut byte = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
            buf.put_u8(byte);
        } else {
            buf.put_u8(byte);
            break;
        }
    }
}

#[inline]
pub fn write_varint_vec(buf: &mut Vec<u8>, val: i32) {
    let mut v = val as u32;
    loop {
        let mut byte = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
            buf.push(byte);
        } else {
            buf.push(byte);
            break;
        }
    }
}

pub struct PacketWriter {
    pub buf: BytesMut,
}

impl PacketWriter {
    #[inline]
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: BytesMut::with_capacity(cap),
        }
    }

    #[inline]
    pub fn new() -> Self {
        Self::with_capacity(64)
    }

    #[inline]
    pub fn write_varint(&mut self, v: i32) {
        write_varint(&mut self.buf, v);
    }

    #[inline]
    pub fn write_u8(&mut self, v: u8) {
        self.buf.put_u8(v);
    }

    #[inline]
    pub fn write_i8(&mut self, v: i8) {
        self.buf.put_i8(v);
    }

    #[inline]
    pub fn write_bool(&mut self, v: bool) {
        self.buf.put_u8(if v { 1 } else { 0 });
    }

    #[inline]
    pub fn write_i16(&mut self, v: i16) {
        self.buf.put_i16(v);
    }

    #[inline]
    pub fn write_u16(&mut self, v: u16) {
        self.buf.put_u16(v);
    }

    #[inline]
    pub fn write_i32(&mut self, v: i32) {
        self.buf.put_i32(v);
    }

    #[inline]
    pub fn write_i64(&mut self, v: i64) {
        self.buf.put_i64(v);
    }

    #[inline]
    pub fn write_u64(&mut self, v: u64) {
        self.buf.put_u64(v);
    }

    #[inline]
    pub fn write_f32(&mut self, v: f32) {
        self.buf.put_f32(v);
    }

    #[inline]
    pub fn write_f64(&mut self, v: f64) {
        self.buf.put_f64(v);
    }

    #[inline]
    pub fn write_uuid(&mut self, u: Uuid) {
        self.buf.put_slice(u.as_bytes());
    }

    #[inline]
    pub fn write_varlong(&mut self, v: i64) {
        let mut v = v as u64;
        while v >= 0x80 {
            self.write_u8(v as u8 | 0x80);
            v >>= 7;
        }
        self.write_u8(v as u8);
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf.to_vec()
    }

    pub fn write_str(&mut self, s: &str) {
        self.write_varint(s.len() as i32);
        self.buf.put_slice(s.as_bytes());
    }

    #[inline]
    pub fn write_bytes(&mut self, b: &[u8]) {
        self.buf.put_slice(b);
    }

    #[inline]
    pub fn write_position(&mut self, pos: BlockPos) {
        self.buf.put_i64(pos.to_packed());
    }

    /// Write a network NBT text compound: TAG_Compound (unnamed) { TAG_String "text": s } TAG_End
    pub fn write_nbt_text(&mut self, text: &str) {
        self.buf.put_u8(0x0A); // TAG_Compound (network root: no name)
        self.buf.put_u8(0x08); // TAG_String
        let key = b"text";
        self.buf.put_u16(key.len() as u16);
        self.buf.put_slice(key);
        let bytes = text.as_bytes();
        let len = bytes.len().min(u16::MAX as usize);
        self.buf.put_u16(len as u16);
        self.buf.put_slice(&bytes[..len]);
        self.buf.put_u8(0x00); // TAG_End
    }

    /// Frame the written packet (which must already begin with packet_id varint) into wire bytes.
    pub fn frame(self, compression_threshold: Option<usize>) -> Bytes {
        frame_raw_body(&self.buf, compression_threshold)
    }
}

impl Default for PacketWriter {
    fn default() -> Self {
        Self::new()
    }
}

/// Frames a packet body (`[packet_id][payload...]`) with length prefix and optional zlib compression.
pub fn frame_raw_body(body: &[u8], compression_threshold: Option<usize>) -> Bytes {
    match compression_threshold {
        None => {
            let mut out = BytesMut::with_capacity(varint_len(body.len() as i32) + body.len());
            write_varint(&mut out, body.len() as i32);
            out.put_slice(body);
            out.freeze()
        }
        Some(threshold) => {
            if body.len() < threshold {
                // Uncompressed packet in compressed mode: [total_len][0][body]
                let inner_len = 1 + body.len();
                let mut out = BytesMut::with_capacity(varint_len(inner_len as i32) + inner_len);
                write_varint(&mut out, inner_len as i32);
                out.put_u8(0);
                out.put_slice(body);
                out.freeze()
            } else {
                let mut enc = ZlibEncoder::new(Vec::with_capacity(body.len() / 2), Compression::fast());
                let _ = enc.write_all(body);
                let compressed = enc.finish().unwrap_or_default();
                let data_len_sz = varint_len(body.len() as i32);
                let inner_len = data_len_sz + compressed.len();
                let mut out = BytesMut::with_capacity(varint_len(inner_len as i32) + inner_len);
                write_varint(&mut out, inner_len as i32);
                write_varint(&mut out, body.len() as i32);
                out.put_slice(&compressed);
                out.freeze()
            }
        }
    }
}

/// Helper to build a framed packet given packet_id and writer closure.
#[inline]
pub fn build_packet(
    packet_id: i32,
    compression: Option<usize>,
    f: impl FnOnce(&mut PacketWriter),
) -> Bytes {
    let mut w = PacketWriter::with_capacity(64);
    w.write_varint(packet_id);
    f(&mut w);
    w.frame(compression)
}

/// Try to extract one complete framed packet from `buf`.
/// Returns `Ok(Some((packet_id, payload_bytes)))` when a full packet is available,
/// `Ok(None)` when more bytes are needed.
pub fn try_decode_frame(
    buf: &mut BytesMut,
    compression_enabled: bool,
) -> ProtoResult<Option<(i32, Bytes)>> {
    if buf.is_empty() {
        return Ok(None);
    }

    // Peek length VarInt
    let (pkt_len, hdr_len) = match peek_varint(buf)? {
        Some(v) => v,
        None => return Ok(None),
    };
    if pkt_len < 0 || (pkt_len as usize) > MAX_PACKET_SIZE {
        return Err(ProtoError::PacketTooLarge(pkt_len.max(0) as usize));
    }
    let total = hdr_len + pkt_len as usize;
    if buf.len() < total {
        return Ok(None);
    }

    // Consume frame
    let mut frame = buf.split_to(total);
    let _ = frame.split_to(hdr_len);

    if !compression_enabled {
        let mut r = PacketReader::new(&frame);
        let packet_id = r.read_varint()?;
        let pos = r.pos;
        let _ = frame.split_to(pos);
        Ok(Some((packet_id, frame.freeze())))
    } else {
        let mut r = PacketReader::new(&frame);
        let data_len = r.read_varint()?;
        if data_len == 0 {
            let packet_id = r.read_varint()?;
            let pos = r.pos;
            let _ = frame.split_to(pos);
            Ok(Some((packet_id, frame.freeze())))
        } else {
            if data_len < 0 || (data_len as usize) > MAX_PACKET_SIZE {
                return Err(ProtoError::PacketTooLarge(data_len.max(0) as usize));
            }
            let compressed = &frame[r.pos..];
            let mut dec = ZlibDecoder::new(compressed);
            let mut raw = Vec::with_capacity(data_len as usize);
            dec.read_to_end(&mut raw)
                .map_err(|e| ProtoError::Compression(e.to_string()))?;
            let mut r2 = PacketReader::new(&raw);
            let packet_id = r2.read_varint()?;
            let payload = Bytes::copy_from_slice(&raw[r2.pos..]);
            Ok(Some((packet_id, payload)))
        }
    }
}

fn peek_varint(buf: &[u8]) -> ProtoResult<Option<(i32, usize)>> {
    let mut result: i32 = 0;
    let mut shift = 0;
    for (i, &byte) in buf.iter().enumerate() {
        if i >= 5 {
            return Err(ProtoError::VarIntTooLong);
        }
        result |= ((byte & 0x7F) as i32) << shift;
        if (byte & 0x80) == 0 {
            return Ok(Some((result, i + 1)));
        }
        shift += 7;
    }
    if buf.len() >= 5 {
        Err(ProtoError::VarIntTooLong)
    } else {
        Ok(None)
    }
}

pub struct PacketReader<'a> {
    data: &'a [u8],
    pub pos: usize,
}

impl<'a> PacketReader<'a> {
    #[inline]
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    #[inline]
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    #[inline]
    pub fn read_bytes(&mut self, len: usize) -> ProtoResult<&'a [u8]> {
        self.read_slice(len)
    }

    #[inline]
    pub fn read_u8(&mut self) -> ProtoResult<u8> {
        if self.pos >= self.data.len() {
            return Err(ProtoError::Eof);
        }
        let b = self.data[self.pos];
        self.pos += 1;
        Ok(b)
    }

    #[inline]
    pub fn read_i8(&mut self) -> ProtoResult<i8> {
        Ok(self.read_u8()? as i8)
    }

    #[inline]
    pub fn read_bool(&mut self) -> ProtoResult<bool> {
        Ok(self.read_u8()? != 0)
    }

    #[inline]
    pub fn read_u16(&mut self) -> ProtoResult<u16> {
        let s = self.read_slice(2)?;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    }

    #[inline]
    pub fn read_i16(&mut self) -> ProtoResult<i16> {
        let s = self.read_slice(2)?;
        Ok(i16::from_be_bytes([s[0], s[1]]))
    }

    #[inline]
    pub fn read_i32(&mut self) -> ProtoResult<i32> {
        let s = self.read_slice(4)?;
        Ok(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    #[inline]
    pub fn read_i64(&mut self) -> ProtoResult<i64> {
        let s = self.read_slice(8)?;
        Ok(i64::from_be_bytes([
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
        ]))
    }

    #[inline]
    pub fn read_u64(&mut self) -> ProtoResult<u64> {
        Ok(self.read_i64()? as u64)
    }

    #[inline]
    pub fn read_f32(&mut self) -> ProtoResult<f32> {
        let s = self.read_slice(4)?;
        Ok(f32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    #[inline]
    pub fn read_f64(&mut self) -> ProtoResult<f64> {
        let s = self.read_slice(8)?;
        Ok(f64::from_be_bytes([
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
        ]))
    }

    #[inline]
    pub fn read_uuid(&mut self) -> ProtoResult<Uuid> {
        let s = self.read_slice(16)?;
        let arr: [u8; 16] = s.try_into().map_err(|_| ProtoError::Eof)?;
        Ok(Uuid::from_bytes(arr))
    }

    #[inline]
    pub fn read_slice(&mut self, len: usize) -> ProtoResult<&'a [u8]> {
        if self.pos + len > self.data.len() {
            return Err(ProtoError::Eof);
        }
        let s = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(s)
    }

    #[inline]
    pub fn read_varint(&mut self) -> ProtoResult<i32> {
        let mut result: i32 = 0;
        let mut shift = 0;
        for _ in 0..5 {
            let byte = self.read_u8()?;
            result |= ((byte & 0x7F) as i32) << shift;
            if (byte & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
        }
        Err(ProtoError::VarIntTooLong)
    }

    #[inline]
    pub fn read_varlong(&mut self) -> ProtoResult<i64> {
        let mut result: i64 = 0;
        let mut shift = 0;
        for _ in 0..10 {
            let byte = self.read_u8()?;
            result |= ((byte & 0x7F) as i64) << shift;
            if (byte & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
        }
        Err(ProtoError::VarIntTooLong)
    }

    pub fn read_str(&mut self, max_bytes: usize) -> ProtoResult<String> {
        let len = self.read_varint()?;
        if len < 0 || (len as usize) > max_bytes {
            return Err(ProtoError::InvalidData(format!("string len {len}")));
        }
        let slice = self.read_slice(len as usize)?;
        std::str::from_utf8(slice)
            .map(|s| s.to_string())
            .map_err(|_| ProtoError::InvalidUtf8)
    }

    #[inline]
    pub fn read_position(&mut self) -> ProtoResult<BlockPos> {
        Ok(BlockPos::from_packed(self.read_i64()?))
    }
}

/// Convert a JSON value from `registry_packets.json` into network NBT compound bytes.
pub fn encode_json_compound_to_network_nbt(val: &serde_json::Value) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    if let serde_json::Value::Object(map) = val {
        out.push(0x0A); // root unnamed TAG_Compound
        write_nbt_compound_fields(&mut out, map);
        out.push(0x00); // TAG_End
    }
    out
}

fn write_nbt_string(out: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    out.extend_from_slice(&(b.len() as u16).to_be_bytes());
    out.extend_from_slice(b);
}

fn write_nbt_compound_fields(out: &mut Vec<u8>, map: &serde_json::Map<String, serde_json::Value>) {
    for (k, v) in map {
        match v {
            serde_json::Value::Bool(b) => {
                out.push(0x01); // TAG_Byte
                write_nbt_string(out, k);
                out.push(if *b { 1 } else { 0 });
            }
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    if i >= i32::MIN as i64 && i <= i32::MAX as i64 {
                        out.push(0x03); // TAG_Int
                        write_nbt_string(out, k);
                        out.extend_from_slice(&(i as i32).to_be_bytes());
                    } else {
                        out.push(0x04); // TAG_Long
                        write_nbt_string(out, k);
                        out.extend_from_slice(&i.to_be_bytes());
                    }
                } else if let Some(f) = n.as_f64() {
                    out.push(0x05); // TAG_Float
                    write_nbt_string(out, k);
                    out.extend_from_slice(&(f as f32).to_be_bytes());
                }
            }
            serde_json::Value::String(s) => {
                out.push(0x08); // TAG_String
                write_nbt_string(out, k);
                write_nbt_string(out, s);
            }
            serde_json::Value::Object(inner) => {
                out.push(0x0A); // TAG_Compound
                write_nbt_string(out, k);
                write_nbt_compound_fields(out, inner);
                out.push(0x00);
            }
            serde_json::Value::Array(arr) => {
                out.push(0x09); // TAG_List
                write_nbt_string(out, k);
                if arr.is_empty() {
                    out.push(0x00); // TAG_End
                    out.extend_from_slice(&0i32.to_be_bytes());
                } else if arr[0].is_string() {
                    out.push(0x08);
                    out.extend_from_slice(&(arr.len() as i32).to_be_bytes());
                    for item in arr {
                        write_nbt_string(out, item.as_str().unwrap_or(""));
                    }
                } else if arr[0].is_object() {
                    out.push(0x0A);
                    out.extend_from_slice(&(arr.len() as i32).to_be_bytes());
                    for item in arr {
                        if let Some(m) = item.as_object() {
                            write_nbt_compound_fields(out, m);
                        }
                        out.push(0x00);
                    }
                } else {
                    out.push(0x03);
                    out.extend_from_slice(&(arr.len() as i32).to_be_bytes());
                    for item in arr {
                        let iv = item.as_i64().unwrap_or(0) as i32;
                        out.extend_from_slice(&iv.to_be_bytes());
                    }
                }
            }
            serde_json::Value::Null => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_pos_roundtrip() {
        for &(x, y, z) in &[(0, 64, 0), (-1234, -64, 9876), (33554431, 319, -33554432)] {
            let p = BlockPos::new(x, y, z);
            assert_eq!(BlockPos::from_packed(p.to_packed()), p);
        }
    }

    #[test]
    fn frame_roundtrip_uncompressed_and_compressed() {
        let payload = vec![42u8; 512];
        let raw = build_packet(0x27, None, |w| w.write_bytes(&payload));
        let mut buf = BytesMut::from(raw.as_ref());
        let (id, out) = try_decode_frame(&mut buf, false).unwrap().unwrap();
        assert_eq!(id, 0x27);
        assert_eq!(out.as_ref(), payload.as_slice());

        let comp = build_packet(0x27, Some(256), |w| w.write_bytes(&payload));
        let mut buf2 = BytesMut::from(comp.as_ref());
        let (id2, out2) = try_decode_frame(&mut buf2, true).unwrap().unwrap();
        assert_eq!(id2, 0x27);
        assert_eq!(out2.as_ref(), payload.as_slice());
    }
}
