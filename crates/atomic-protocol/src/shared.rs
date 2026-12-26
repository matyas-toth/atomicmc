//! Shared immutable protocol assets allocated ONCE globally and shared zero-copy
//! across all tenants (1 to 100,000+ servers).

use crate::ids::{config_cb, play_cb};
use crate::packets::{
    encode_brand_cb, encode_finish_configuration_cb, encode_game_event,
    encode_known_packs_cb,
};
use crate::types::{build_packet, encode_json_compound_to_network_nbt};
use bytes::Bytes;
use std::collections::BTreeMap;
use std::io::Read;

/// See `tools/gen_protocol_data.py`.
static JOIN_DATA: &[u8] = include_bytes!("../data/join.bin");

/// Records of [`JOIN_DATA`]: kind and payload.
fn join_records() -> Vec<(u8, Vec<u8>)> {
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(JOIN_DATA).read_to_end(&mut raw).expect("embedded join.bin must inflate");
    let mut out = Vec::new();
    let mut r = &raw[..];
    while r.len() >= 5 {
        let n = u32::from_le_bytes([r[1], r[2], r[3], r[4]]) as usize;
        let body = &r[5..5 + n];
        out.push((r[0], if matches!(r[0], 4 | 5) { with_help(body) } else { body.to_vec() }));
        r = &r[5 + n..];
    }
    out
}

/// The command tree with `/help [<command>]`, which Bukkit replaces by its own.
fn with_help(tree: &[u8]) -> Vec<u8> {
    let mut r = crate::types::PacketReader::new(tree);
    let mut head = || Some((r.read_varint().ok()?, r.read_u8().ok()?, r.read_varint().ok()?));
    let Some((nodes, flags, children)) = head() else { return tree.to_vec() };
    let mut w = crate::types::PacketWriter::new();
    w.write_varint(nodes + 2);
    w.write_u8(flags);
    w.write_varint(children + 1);
    w.write_varint(nodes);
    let rest = r.pos;
    // The index of the root closes the packet.
    w.write_bytes(&tree[rest..tree.len() - 1]);
    w.write_u8(5);
    w.write_varint(1);
    w.write_varint(nodes + 1);
    w.write_str("help");
    w.write_u8(6);
    w.write_varint(0);
    w.write_str("command");
    w.write_varint(5);
    w.write_varint(2);
    w.write_varint(0);
    w.into_bytes()
}

/// Body of the packet with the command tree of an operator or anyone else.
pub fn command_tree(op: bool) -> Vec<u8> {
    join_records().into_iter().find(|r| r.0 == if op { 4 } else { 5 }).map_or_else(Vec::new, |r| r.1)
}

/// Id of an entry (without its namespace) in a registry the client is sent.
pub fn registry_index(registry: &str, name: &str) -> Option<i32> {
    registry_names(registry).iter().position(|n| n == name).map(|i| i as i32)
}

/// Every entry (without its namespace) of a registry the client is sent.
pub fn registry_names(registry: &str) -> &'static [String] {
    static R: std::sync::OnceLock<std::collections::HashMap<String, Vec<String>>> = std::sync::OnceLock::new();
    let all = R.get_or_init(|| {
        let mut out = std::collections::HashMap::new();
        for (_, body) in join_records().into_iter().filter(|r| r.0 == 0) {
            let mut r = crate::types::PacketReader::new(&body);
            let Ok(id) = r.read_str(256) else { continue };
            let mut names = Vec::new();
            for _ in 0..r.read_varint().unwrap_or(0) {
                let Ok(n) = r.read_str(256) else { break };
                // The entries themselves come from the vanilla pack.
                if r.read_bool().unwrap_or(true) {
                    break;
                }
                names.push(n.trim_start_matches("minecraft:").to_string());
            }
            out.insert(id.trim_start_matches("minecraft:").trim_start_matches("worldgen/").to_string(), names);
        }
        out
    });
    all.get(registry).map_or(&[], Vec::as_slice)
}

const REGISTRY_PACKETS_JSON: &str = include_str!("../data/registry_packets.json");

/// Pre-encoded Configuration & Play static packets shared across every tenant in the hypervisor.
/// Zero per-tenant allocation, zero per-join serialization CPU.
pub struct SharedProtocolAssets {
    pub known_packs: Bytes,
    /// Pre-encoded RegistryData packets assuming client acknowledged `minecraft:core 1.21.8`
    /// (sends `PrefixedOptional::None` for vanilla entries — tiny wire size!).
    pub registry_packets_compact: Vec<Bytes>,
    /// Pre-encoded RegistryData packets with full inline NBT (fallback if client has no known packs).
    pub registry_packets_full: Vec<Bytes>,
    pub update_tags: Bytes,
    pub brand: Bytes,
    pub finish_configuration: Bytes,
    pub game_event_start_chunks: Bytes,
    pub update_enabled_features: Bytes,
    /// Recipe property sets and the stonecutter list.
    pub recipes: Bytes,
    /// The command trees of everyone and of operators.
    commands: [Bytes; 2],
}

impl SharedProtocolAssets {
    pub fn build(compression: Option<usize>) -> Self {
        let parsed: BTreeMap<String, BTreeMap<String, serde_json::Value>> =
            serde_json::from_str(REGISTRY_PACKETS_JSON)
                .expect("embedded registry_packets.json must be valid JSON");

        let mut compact = Vec::new();
        let (mut tags, mut features, mut recipes, mut commands) = (Bytes::new(), Bytes::new(), Bytes::new(), [Bytes::new(), Bytes::new()]);
        for (kind, body) in join_records() {
            let id = [config_cb::REGISTRY_DATA, config_cb::UPDATE_TAGS, config_cb::UPDATE_ENABLED_FEATURES, play_cb::UPDATE_RECIPES, play_cb::COMMANDS, play_cb::COMMANDS];
            let pkt = build_packet(id[kind as usize], compression, |w| w.write_bytes(&body));
            match kind {
                0 => compact.push((body, pkt)),
                1 => tags = pkt,
                2 => features = pkt,
                3 => recipes = pkt,
                4 => commands[1] = pkt,
                _ => commands[0] = pkt,
            }
        }
        // Without the vanilla pack a client needs the entries themselves; registries that have no
        // embedded copy are sent by name.
        let mut registry_packets_full: Vec<Bytes> = compact
            .iter()
            .filter(|(b, _)| !parsed.keys().any(|k| b[1..].starts_with(k.as_bytes())))
            .map(|(_, p)| p.clone())
            .collect();
        for (registry_id, entries) in &parsed {
            // Full NBT packet (fallback)
            let pkt_full = build_packet(config_cb::REGISTRY_DATA, compression, |w| {
                w.write_str(registry_id);
                w.write_varint(entries.len() as i32);
                for (entry_id, val) in entries {
                    if entry_id.contains(':') {
                        w.write_str(entry_id);
                    } else {
                        let full = format!("minecraft:{entry_id}");
                        w.write_str(&full);
                    }
                    let nbt = encode_json_compound_to_network_nbt(val);
                    if nbt.is_empty() {
                        w.write_bool(false);
                    } else {
                        w.write_bool(true);
                        w.write_bytes(&nbt);
                    }
                }
            });
            registry_packets_full.push(pkt_full);
        }

        Self {
            known_packs: encode_known_packs_cb(compression),
            registry_packets_compact: compact.into_iter().map(|(_, p)| p).collect(),
            registry_packets_full,
            update_tags: tags,
            brand: encode_brand_cb("AtomicMC", compression),
            finish_configuration: encode_finish_configuration_cb(compression),
            game_event_start_chunks: encode_game_event(13, 0.0, compression),
            update_enabled_features: features,
            recipes,
            commands,
        }
    }

    /// The command tree of an operator or anyone else.
    pub fn commands(&self, op: bool) -> Bytes {
        self.commands[op as usize].clone()
    }

    pub fn total_shared_bytes(&self) -> usize {
        self.known_packs.len()
            + self.registry_packets_compact.iter().map(|b| b.len()).sum::<usize>()
            + self.registry_packets_full.iter().map(|b| b.len()).sum::<usize>()
            + self.update_tags.len()
            + self.brand.len()
            + self.finish_configuration.len()
            + self.game_event_start_chunks.len()
            + self.update_enabled_features.len()
            + self.recipes.len()
            + self.commands.iter().map(Bytes::len).sum::<usize>()
    }
}
