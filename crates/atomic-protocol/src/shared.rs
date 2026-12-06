//! Shared immutable protocol assets allocated ONCE globally and shared zero-copy
//! across all tenants (1 to 100,000+ servers).

use crate::ids::config_cb;
use crate::packets::{
    encode_brand_cb, encode_empty_update_tags, encode_finish_configuration_cb, encode_game_event,
    encode_known_packs_cb,
};
use crate::types::{build_packet, encode_json_compound_to_network_nbt};
use bytes::Bytes;
use std::collections::BTreeMap;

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
}

impl SharedProtocolAssets {
    pub fn build(compression: Option<usize>) -> Self {
        let parsed: BTreeMap<String, BTreeMap<String, serde_json::Value>> =
            serde_json::from_str(REGISTRY_PACKETS_JSON)
                .expect("embedded registry_packets.json must be valid JSON");

        let mut registry_packets_compact = Vec::with_capacity(parsed.len());
        let mut registry_packets_full = Vec::with_capacity(parsed.len());

        // Ensure deterministic order; minecraft:dimension_type has "overworld" at index 0.
        for (registry_id, entries) in &parsed {
            // Compact packet (client uses built-in minecraft:core 1.21.8 pack)
            let pkt_compact = build_packet(config_cb::REGISTRY_DATA, compression, |w| {
                w.write_str(registry_id);
                w.write_varint(entries.len() as i32);
                for entry_id in entries.keys() {
                    if entry_id.contains(':') {
                        w.write_str(entry_id);
                    } else {
                        let full = format!("minecraft:{entry_id}");
                        w.write_str(&full);
                    }
                    w.write_bool(false); // None (use known pack)
                }
            });
            registry_packets_compact.push(pkt_compact);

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
            registry_packets_compact,
            registry_packets_full,
            update_tags: encode_empty_update_tags(compression),
            brand: encode_brand_cb("AtomicMC", compression),
            finish_configuration: encode_finish_configuration_cb(compression),
            game_event_start_chunks: encode_game_event(13, 0.0, compression),
        }
    }

    pub fn total_shared_bytes(&self) -> usize {
        self.known_packs.len()
            + self.registry_packets_compact.iter().map(|b| b.len()).sum::<usize>()
            + self.registry_packets_full.iter().map(|b| b.len()).sum::<usize>()
            + self.update_tags.len()
            + self.brand.len()
            + self.finish_configuration.len()
            + self.game_event_start_chunks.len()
    }
}
