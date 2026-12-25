//! Pure-Rust Minecraft Java Edition 1.21.8 Anvil `.mca` Region File Importer & Exporter.
//!
//! Supports the official Mojang `.mca` 32x32 chunk region format:
//! - 8 KiB header: 1,024 x 4-byte sector location entries (`(offset << 8) | sector_count`)
//!   followed by 1,024 x 4-byte big-endian Unix timestamps.
//! - Per-chunk payloads: 4-byte big-endian byte length, 1-byte compression type
//!   (`1 = Gzip`, `2 = Zlib`, `3 = Uncompressed`), followed by vanilla Java NBT root compound:
//!   `DataVersion = 4440`, `xPos`, `zPos`, `yPos`, `Status = "minecraft:full"`, and
//!   `sections: List[Compound { Y, block_states: { palette, data? } }]`.
//! - Uses MC 1.16+ non-spanning bit-packed `LongArray` (`bits = max(4, ceil(log2(palette.len())))`,
//!   `per_long = 64 / bits`, index `y * 256 + z * 16 + x`).

use crate::overlay::TenantWorld;
use crate::section::SectionInterner;
use crate::{ChunkPos, SECTION_VOLUME};
use atomic_protocol::types::BlockPos;
use flate2::Compression;
use flate2::read::{GzDecoder, ZlibDecoder};
use flate2::write::ZlibEncoder;
use std::collections::HashMap;
use std::io::{Read, Write};

/// Minecraft Java Edition 1.21.8 Anvil `DataVersion`.
pub const MC_1_21_8_DATA_VERSION: i32 = 4440;
const SECTOR_BYTES: usize = 4096;
const HEADER_BYTES: usize = 8192;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct McaImportStats {
    pub chunks_read: usize,
    pub blocks_applied: usize,
}

// ---------------------------------------------------------------------------
// Minimal zero-dependency Big-Endian Java NBT writer
// ---------------------------------------------------------------------------
const TAG_END: u8 = 0;
const TAG_BYTE: u8 = 1;
const TAG_SHORT: u8 = 2;
const TAG_INT: u8 = 3;
const TAG_LONG: u8 = 4;
const TAG_FLOAT: u8 = 5;
const TAG_DOUBLE: u8 = 6;
const TAG_BYTE_ARRAY: u8 = 7;
const TAG_STRING: u8 = 8;
const TAG_LIST: u8 = 9;
const TAG_COMPOUND: u8 = 10;
const TAG_INT_ARRAY: u8 = 11;
const TAG_LONG_ARRAY: u8 = 12;

fn nbt_write_str(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    out.extend_from_slice(bytes);
}

fn nbt_write_tag_header(out: &mut Vec<u8>, tag: u8, name: &str) {
    out.push(tag);
    nbt_write_str(out, name);
}

fn nbt_write_byte(out: &mut Vec<u8>, name: &str, v: i8) {
    nbt_write_tag_header(out, TAG_BYTE, name);
    out.push(v as u8);
}

fn nbt_write_int(out: &mut Vec<u8>, name: &str, v: i32) {
    nbt_write_tag_header(out, TAG_INT, name);
    out.extend_from_slice(&v.to_be_bytes());
}

fn nbt_write_string(out: &mut Vec<u8>, name: &str, v: &str) {
    nbt_write_tag_header(out, TAG_STRING, name);
    nbt_write_str(out, v);
}

fn nbt_write_long_array(out: &mut Vec<u8>, name: &str, arr: &[i64]) {
    nbt_write_tag_header(out, TAG_LONG_ARRAY, name);
    out.extend_from_slice(&(arr.len() as i32).to_be_bytes());
    for &w in arr {
        out.extend_from_slice(&w.to_be_bytes());
    }
}

/// Encode a single chunk from `world` into uncompressed vanilla Java Edition 1.21.8 Anvil NBT.
pub fn encode_chunk_anvil_nbt(world: &TenantWorld, cpos: ChunkPos) -> Vec<u8> {
    encode_chunk_anvil_nbt_with_extra(world, cpos, &[])
}

/// Like [`encode_chunk_anvil_nbt`], inserting `extra_root_fields` (pre-encoded named NBT tags,
/// e.g. a `block_entities` list) into the root compound before its end tag.
pub fn encode_chunk_anvil_nbt_with_extra(
    world: &TenantWorld,
    cpos: ChunkPos,
    extra_root_fields: &[u8],
) -> Vec<u8> {
    let min_y = world.dimension.min_y();
    let num_sections = world.dimension.num_sections();
    let min_sec_y = min_y / 16;

    let mut out = Vec::with_capacity(8192);
    // Root Compound ""
    nbt_write_tag_header(&mut out, TAG_COMPOUND, "");
    nbt_write_int(&mut out, "DataVersion", MC_1_21_8_DATA_VERSION);
    nbt_write_int(&mut out, "xPos", cpos.x);
    nbt_write_int(&mut out, "zPos", cpos.z);
    nbt_write_int(&mut out, "yPos", min_sec_y);
    nbt_write_string(&mut out, "Status", "minecraft:full");

    // sections: TAG_List of TAG_Compound
    nbt_write_tag_header(&mut out, TAG_LIST, "sections");
    out.push(TAG_COMPOUND);
    out.extend_from_slice(&(num_sections as i32).to_be_bytes());

    let mut states = [0u16; SECTION_VOLUME];
    for si in 0..num_sections {
        let sec_y = min_sec_y + si as i32;
        let base_y = min_y + (si as i32) * 16;
        let mut palette: Vec<u16> = Vec::with_capacity(16);
        let mut pal_map: HashMap<u16, usize> = HashMap::with_capacity(16);

        for ly in 0..16 {
            let wy = base_y + ly;
            for lz in 0..16 {
                let wz = cpos.z * 16 + lz;
                for lx in 0..16 {
                    let wx = cpos.x * 16 + lx;
                    let st = world.get_block(BlockPos::new(wx, wy, wz));
                    let idx = (ly as usize) * 256 + (lz as usize) * 16 + (lx as usize);
                    states[idx] = st;
                    pal_map.entry(st).or_insert_with(|| {
                        let pid = palette.len();
                        palette.push(st);
                        pid
                    });
                }
            }
        }

        // Section compound body
        nbt_write_byte(&mut out, "Y", sec_y as i8);
        nbt_write_tag_header(&mut out, TAG_COMPOUND, "block_states");

        // palette: List[Compound { Name: String, AtomicState: Int }]
        nbt_write_tag_header(&mut out, TAG_LIST, "palette");
        out.push(TAG_COMPOUND);
        out.extend_from_slice(&(palette.len() as i32).to_be_bytes());
        for &st in &palette {
            let bdef = atomic_data::block_def_for_state(st);
            let full_name = format!("minecraft:{}", bdef.name);
            nbt_write_string(&mut out, "Name", &full_name);
            let props = atomic_data::block_state::state_properties(st);
            if !props.is_empty() {
                nbt_write_tag_header(&mut out, TAG_COMPOUND, "Properties");
                for (k, v) in props {
                    nbt_write_string(&mut out, k, v);
                }
                out.push(TAG_END);
            }
            // Store exact state id as optional auxiliary tag (ignored by vanilla, exact lossless for roundtrips)
            nbt_write_int(&mut out, "AtomicState", st as i32);
            out.push(TAG_END);
        }

        if palette.len() > 1 {
            let bits = (usize::BITS - (palette.len() - 1).leading_zeros()).max(4) as usize;
            let per_long = 64 / bits;
            let num_longs = SECTION_VOLUME.div_ceil(per_long);
            let mut longs = vec![0i64; num_longs];
            for (i, &st) in states.iter().enumerate() {
                let pid = pal_map[&st] as u64;
                let li = i / per_long;
                let bit_off = (i % per_long) * bits;
                longs[li] |= (pid << bit_off) as i64;
            }
            nbt_write_long_array(&mut out, "data", &longs);
        }

        out.push(TAG_END); // end block_states
        out.push(TAG_END); // end section compound
    }

    out.extend_from_slice(extra_root_fields);
    out.push(TAG_END); // end root compound
    out
}

/// Export all modified chunks (plus any explicitly listed chunks) belonging to region `(rx, rz)`
/// into a valid Minecraft Java `.mca` region binary buffer.
pub fn export_world_to_mca_region(
    world: &TenantWorld,
    region_x: i32,
    region_z: i32,
    extra_chunks: &[ChunkPos],
) -> Vec<u8> {
    let mut target_chunks: Vec<ChunkPos> = Vec::new();
    for &cpos in world.chunks.keys() {
        if cpos.x.div_euclid(32) == region_x && cpos.z.div_euclid(32) == region_z {
            target_chunks.push(cpos);
        }
    }
    for &cpos in extra_chunks {
        if cpos.x.div_euclid(32) == region_x
            && cpos.z.div_euclid(32) == region_z
            && !target_chunks.contains(&cpos)
        {
            target_chunks.push(cpos);
        }
    }
    let payloads = target_chunks
        .into_iter()
        .map(|c| (c, encode_chunk_anvil_nbt(world, c)))
        .collect();
    build_region_file(payloads)
}

/// Assemble a `.mca` region file from uncompressed per-chunk root NBT payloads (chunk positions
/// must all lie in the same region). Used for both `region/` and `entities/` files.
pub fn build_region_file(mut chunks: Vec<(ChunkPos, Vec<u8>)>) -> Vec<u8> {
    chunks.sort_by_key(|(c, _)| (c.z, c.x));
    let mut out = vec![0u8; HEADER_BYTES];
    let mut next_sector: u32 = 2; // Sectors 0 and 1 are the 8 KiB header
    let timestamp_sec: u32 = 1_760_000_000;

    for (cpos, raw_nbt) in chunks {
        let local_x = cpos.x.rem_euclid(32) as usize;
        let local_z = cpos.z.rem_euclid(32) as usize;
        let slot = local_x + local_z * 32;

        let mut enc = ZlibEncoder::new(Vec::with_capacity(raw_nbt.len() / 2), Compression::fast());
        let _ = enc.write_all(&raw_nbt);
        let compressed = enc.finish().unwrap_or_default();

        // Payload header: 4-byte length (= 1 + compressed.len()) + 1-byte compression type (2 = Zlib)
        let payload_len = (1 + compressed.len()) as u32;
        let total_bytes = 4 + payload_len as usize;
        let sector_count = total_bytes.div_ceil(SECTOR_BYTES) as u32;
        if sector_count == 0 || sector_count > 255 {
            continue;
        }

        let loc_entry: u32 = (next_sector << 8) | (sector_count & 0xFF);
        out[slot * 4..slot * 4 + 4].copy_from_slice(&loc_entry.to_be_bytes());
        out[SECTOR_BYTES + slot * 4..SECTOR_BYTES + slot * 4 + 4]
            .copy_from_slice(&timestamp_sec.to_be_bytes());

        out.extend_from_slice(&payload_len.to_be_bytes());
        out.push(2); // Zlib compression
        out.extend_from_slice(&compressed);
        let pad = (sector_count as usize) * SECTOR_BYTES - total_bytes;
        if pad > 0 {
            out.resize(out.len() + pad, 0);
        }
        next_sector += sector_count;
    }

    out
}

// ---------------------------------------------------------------------------
// Minimal zero-dependency Big-Endian Java NBT reader for Anvil chunks
// ---------------------------------------------------------------------------
struct NbtReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> NbtReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }
    fn read_u8(&mut self) -> Result<u8, String> {
        if self.pos >= self.buf.len() {
            return Err("unexpected EOF in NBT".into());
        }
        let b = self.buf[self.pos];
        self.pos += 1;
        Ok(b)
    }
    fn read_i8(&mut self) -> Result<i8, String> {
        Ok(self.read_u8()? as i8)
    }
    fn read_u16(&mut self) -> Result<u16, String> {
        if self.pos + 2 > self.buf.len() {
            return Err("unexpected EOF reading u16".into());
        }
        let v = u16::from_be_bytes([self.buf[self.pos], self.buf[self.pos + 1]]);
        self.pos += 2;
        Ok(v)
    }
    fn read_i32(&mut self) -> Result<i32, String> {
        if self.pos + 4 > self.buf.len() {
            return Err("unexpected EOF reading i32".into());
        }
        let v = i32::from_be_bytes([
            self.buf[self.pos],
            self.buf[self.pos + 1],
            self.buf[self.pos + 2],
            self.buf[self.pos + 3],
        ]);
        self.pos += 4;
        Ok(v)
    }
    fn read_i64(&mut self) -> Result<i64, String> {
        if self.pos + 8 > self.buf.len() {
            return Err("unexpected EOF reading i64".into());
        }
        let v = i64::from_be_bytes(self.buf[self.pos..self.pos + 8].try_into().unwrap());
        self.pos += 8;
        Ok(v)
    }
    fn read_str(&mut self) -> Result<String, String> {
        let len = self.read_u16()? as usize;
        if self.pos + len > self.buf.len() {
            return Err("unexpected EOF reading string".into());
        }
        let s = String::from_utf8_lossy(&self.buf[self.pos..self.pos + len]).into_owned();
        self.pos += len;
        Ok(s)
    }
    fn skip_bytes(&mut self, n: usize) -> Result<(), String> {
        if self.pos + n > self.buf.len() {
            return Err("unexpected EOF skipping bytes".into());
        }
        self.pos += n;
        Ok(())
    }
    fn skip_payload(&mut self, tag: u8) -> Result<(), String> {
        match tag {
            TAG_END => Ok(()),
            TAG_BYTE => self.skip_bytes(1),
            TAG_SHORT => self.skip_bytes(2),
            TAG_INT | TAG_FLOAT => self.skip_bytes(4),
            TAG_LONG | TAG_DOUBLE => self.skip_bytes(8),
            TAG_BYTE_ARRAY => {
                let n = self.read_i32()?.max(0) as usize;
                self.skip_bytes(n)
            }
            TAG_STRING => {
                let n = self.read_u16()? as usize;
                self.skip_bytes(n)
            }
            TAG_LIST => {
                let elem_tag = self.read_u8()?;
                let len = self.read_i32()?.max(0) as usize;
                for _ in 0..len {
                    self.skip_payload(elem_tag)?;
                }
                Ok(())
            }
            TAG_COMPOUND => loop {
                let t = self.read_u8()?;
                if t == TAG_END {
                    return Ok(());
                }
                let _ = self.read_str()?;
                self.skip_payload(t)?;
            },
            TAG_INT_ARRAY => {
                let n = self.read_i32()?.max(0) as usize;
                self.skip_bytes(n * 4)
            }
            TAG_LONG_ARRAY => {
                let n = self.read_i32()?.max(0) as usize;
                self.skip_bytes(n * 8)
            }
            other => Err(format!("unknown NBT tag {other}")),
        }
    }
}

struct DecodedSection {
    y: i8,
    palette: Vec<u16>,
    data: Vec<i64>,
}

fn decode_palette_entry(r: &mut NbtReader<'_>) -> Result<u16, String> {
    let mut name = String::new();
    let mut atomic_state: Option<u16> = None;
    loop {
        let t = r.read_u8()?;
        if t == TAG_END {
            break;
        }
        let k = r.read_str()?;
        match (t, k.as_str()) {
            (TAG_STRING, "Name") => name = r.read_str()?,
            (TAG_INT, "AtomicState") => {
                let v = r.read_i32()?;
                if (0..atomic_data::NUM_BLOCK_STATES as i32).contains(&v) {
                    atomic_state = Some(v as u16);
                }
            }
            _ => r.skip_payload(t)?,
        }
    }
    if let Some(st) = atomic_state {
        return Ok(st);
    }
    let clean = name.strip_prefix("minecraft:").unwrap_or(&name);
    Ok(atomic_data::default_state_by_name(clean).unwrap_or(0))
}

fn decode_section(r: &mut NbtReader<'_>) -> Result<DecodedSection, String> {
    let mut y: i8 = 0;
    let mut palette: Vec<u16> = Vec::new();
    let mut data: Vec<i64> = Vec::new();
    loop {
        let t = r.read_u8()?;
        if t == TAG_END {
            break;
        }
        let k = r.read_str()?;
        match (t, k.as_str()) {
            (TAG_BYTE, "Y") => y = r.read_i8()?,
            (TAG_COMPOUND, "block_states") => loop {
                let bt = r.read_u8()?;
                if bt == TAG_END {
                    break;
                }
                let bk = r.read_str()?;
                match (bt, bk.as_str()) {
                    (TAG_LIST, "palette") => {
                        let et = r.read_u8()?;
                        let len = r.read_i32()?.max(0) as usize;
                        if et == TAG_COMPOUND {
                            palette.reserve(len);
                            for _ in 0..len {
                                palette.push(decode_palette_entry(r)?);
                            }
                        } else {
                            for _ in 0..len {
                                r.skip_payload(et)?;
                            }
                        }
                    }
                    (TAG_LONG_ARRAY, "data") => {
                        let len = r.read_i32()?.max(0) as usize;
                        data.reserve(len);
                        for _ in 0..len {
                            data.push(r.read_i64()?);
                        }
                    }
                    _ => r.skip_payload(bt)?,
                }
            },
            _ => r.skip_payload(t)?,
        }
    }
    Ok(DecodedSection { y, palette, data })
}

/// Import a single uncompressed Anvil chunk NBT blob into `world` (diffed against procedural base
/// so unchanged blocks preserve AtomicMC's sparse CoW overlay efficiency!).
pub fn import_chunk_anvil_nbt(
    nbt_bytes: &[u8],
    world: &mut TenantWorld,
    interner: &SectionInterner,
) -> Result<usize, String> {
    let mut r = NbtReader::new(nbt_bytes);
    let root_tag = r.read_u8()?;
    if root_tag != TAG_COMPOUND {
        return Err(format!("expected root compound (10), got {root_tag}"));
    }
    let _root_name = r.read_str()?;

    let mut cx: i32 = 0;
    let mut cz: i32 = 0;
    let mut sections: Vec<DecodedSection> = Vec::new();

    loop {
        let t = r.read_u8()?;
        if t == TAG_END {
            break;
        }
        let k = r.read_str()?;
        match (t, k.as_str()) {
            (TAG_INT, "xPos") => cx = r.read_i32()?,
            (TAG_INT, "zPos") => cz = r.read_i32()?,
            (TAG_LIST, "sections") => {
                let et = r.read_u8()?;
                let len = r.read_i32()?.max(0) as usize;
                if et == TAG_COMPOUND {
                    for _ in 0..len {
                        sections.push(decode_section(&mut r)?);
                    }
                } else {
                    for _ in 0..len {
                        r.skip_payload(et)?;
                    }
                }
            }
            _ => r.skip_payload(t)?,
        }
    }

    let mut applied = 0usize;
    let min_y = world.dimension.min_y();
    let max_y = world.dimension.max_y();

    for sec in sections {
        if sec.palette.is_empty() {
            continue;
        }
        let base_y = (sec.y as i32) * 16;
        if base_y < min_y || base_y + 15 > max_y {
            continue;
        }
        if sec.palette.len() == 1 {
            let st = sec.palette[0];
            for ly in 0..16 {
                let wy = base_y + ly;
                for lz in 0..16 {
                    let wz = cz * 16 + lz;
                    for lx in 0..16 {
                        let bp = BlockPos::new(cx * 16 + lx, wy, wz);
                        if world.get_block(bp) != st {
                            let _ = world.set_block_raw(bp, st, interner);
                            applied += 1;
                        }
                    }
                }
            }
            continue;
        }
        let bits = (usize::BITS - (sec.palette.len() - 1).leading_zeros()).max(4) as usize;
        let per_long = 64 / bits;
        let mask = (1u64 << bits) - 1;
        for i in 0..SECTION_VOLUME {
            let li = i / per_long;
            let bit_off = (i % per_long) * bits;
            let pid = if li < sec.data.len() {
                (((sec.data[li] as u64) >> bit_off) & mask) as usize
            } else {
                0
            };
            let st = *sec.palette.get(pid).unwrap_or(&0);
            let ly = (i / 256) as i32;
            let lz = ((i / 16) % 16) as i32;
            let lx = (i % 16) as i32;
            let bp = BlockPos::new(cx * 16 + lx, base_y + ly, cz * 16 + lz);
            if world.get_block(bp) != st {
                let _ = world.set_block_raw(bp, st, interner);
                applied += 1;
            }
        }
    }

    Ok(applied)
}

/// Import an entire `.mca` region file into `world`.
pub fn import_mca_region_into_world(
    mca_bytes: &[u8],
    world: &mut TenantWorld,
    interner: &SectionInterner,
) -> Result<McaImportStats, String> {
    if mca_bytes.len() < HEADER_BYTES {
        return Err("MCA file smaller than 8 KiB header".into());
    }
    let mut stats = McaImportStats::default();
    for slot in 0..1024 {
        let loc = u32::from_be_bytes([
            mca_bytes[slot * 4],
            mca_bytes[slot * 4 + 1],
            mca_bytes[slot * 4 + 2],
            mca_bytes[slot * 4 + 3],
        ]);
        let offset_sectors = (loc >> 8) as usize;
        let count_sectors = (loc & 0xFF) as usize;
        if offset_sectors == 0 || count_sectors == 0 {
            continue;
        }
        let byte_off = offset_sectors * SECTOR_BYTES;
        if byte_off + 5 > mca_bytes.len() {
            continue;
        }
        let length = u32::from_be_bytes([
            mca_bytes[byte_off],
            mca_bytes[byte_off + 1],
            mca_bytes[byte_off + 2],
            mca_bytes[byte_off + 3],
        ]) as usize;
        if length < 1 || byte_off + 4 + length > mca_bytes.len() {
            continue;
        }
        let compression = mca_bytes[byte_off + 4];
        let payload = &mca_bytes[byte_off + 5..byte_off + 4 + length];

        let mut raw = Vec::new();
        match compression {
            1 => {
                let mut dec = GzDecoder::new(payload);
                dec.read_to_end(&mut raw)
                    .map_err(|e| format!("gzip error: {e}"))?;
            }
            2 => {
                let mut dec = ZlibDecoder::new(payload);
                dec.read_to_end(&mut raw)
                    .map_err(|e| format!("zlib error: {e}"))?;
            }
            3 => raw.extend_from_slice(payload),
            other => return Err(format!("unsupported MCA compression type {other}")),
        }

        stats.blocks_applied += import_chunk_anvil_nbt(&raw, world, interner)?;
        stats.chunks_read += 1;
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Dimension;

    #[test]
    fn anvil_mca_region_export_and_import_roundtrip() {
        let interner = SectionInterner::new();
        let mut src = TenantWorld::new_in_dimension(Dimension::Overworld, 42);
        let gold = atomic_data::default_state_by_name("gold_block").unwrap();
        let diamond = atomic_data::default_state_by_name("diamond_block").unwrap();
        let oak_log_id = atomic_data::block_id_by_name("oak_log").unwrap();
        let oak_log_x = atomic_data::resolve_placement_state(oak_log_id, 4, 0.5, 0.0, 0.0, false);

        let p1 = BlockPos::new(3, -50, 5);
        let p2 = BlockPos::new(7, 80, 9);
        let p3 = BlockPos::new(12, 180, 14);
        src.set_block_raw(p1, gold, &interner);
        src.set_block_raw(p2, diamond, &interner);
        src.set_block_raw(p3, oak_log_x, &interner);

        let mca = export_world_to_mca_region(&src, 0, 0, &[]);
        assert!(mca.len() >= HEADER_BYTES + SECTOR_BYTES);
        assert_eq!(mca.len() % SECTOR_BYTES, 0);

        let mut dst = TenantWorld::new_in_dimension(Dimension::Overworld, 42);
        assert_ne!(dst.get_block(p1), gold);
        assert_ne!(dst.get_block(p2), diamond);
        assert_ne!(dst.get_block(p3), oak_log_x);

        let stats = import_mca_region_into_world(&mca, &mut dst, &interner).expect("import ok");
        assert_eq!(stats.chunks_read, 1);
        assert_eq!(stats.blocks_applied, 3);
        assert_eq!(dst.get_block(p1), gold);
        assert_eq!(dst.get_block(p2), diamond);
        assert_eq!(dst.get_block(p3), oak_log_x);
    }
}
