//! Generic vanilla block-state <-> property conversion.
//!
//! Vanilla numbers a block's states as `min_state + mixed_radix(value indices)` over the block's
//! properties sorted by name (values in declaration order). `tools/gen_block_states.py` verifies
//! that rule against the PaperMC 1.21.8 `blocks.json` report and emits only the compact property
//! schemas, so no per-state table is needed.

use crate::generated::block_states::{BLOCK_PROP_LEN, BLOCK_PROP_LIST, BLOCK_PROP_START, PROP_SCHEMAS};
use crate::{block_def, block_id_by_name, state_to_block_id};

/// One property of a block: its name and allowed values.
#[derive(Debug, Clone, Copy)]
pub struct PropertyDef {
    pub name: &'static str,
    pub values: &'static [&'static str],
}

#[inline]
fn schema_list(block_id: u16) -> &'static [u8] {
    let b = block_id as usize;
    if b >= BLOCK_PROP_START.len() {
        return &[];
    }
    let start = BLOCK_PROP_START[b] as usize;
    let len = BLOCK_PROP_LEN[b] as usize;
    &BLOCK_PROP_LIST[start..start + len]
}

/// Properties of `block_id`, sorted by name (the state-numbering order).
pub fn block_properties(block_id: u16) -> impl Iterator<Item = PropertyDef> {
    schema_list(block_id).iter().map(|&i| {
        let (name, values) = PROP_SCHEMAS[i as usize];
        PropertyDef { name, values }
    })
}

/// Decode a state into its per-property value indices (in sorted property order).
fn value_indices(state: u16) -> (u16, [u8; 8], usize) {
    let bid = state_to_block_id(state);
    let def = block_def(bid);
    let list = schema_list(bid);
    let mut rem = state.saturating_sub(def.min_state) as usize;
    let mut out = [0u8; 8];
    for (i, &si) in list.iter().enumerate().rev() {
        let n = PROP_SCHEMAS[si as usize].1.len();
        out[i] = (rem % n) as u8;
        rem /= n;
    }
    (bid, out, list.len())
}

fn encode_indices(block_id: u16, idx: &[u8]) -> u16 {
    let def = block_def(block_id);
    let mut acc: usize = 0;
    for (i, &si) in schema_list(block_id).iter().enumerate() {
        let n = PROP_SCHEMAS[si as usize].1.len();
        acc = acc * n + idx[i] as usize;
    }
    def.min_state + acc as u16
}

/// Value of property `name` for `state`, if the block has that property.
pub fn get_property(state: u16, name: &str) -> Option<&'static str> {
    let (bid, idx, n) = value_indices(state);
    let list = schema_list(bid);
    (0..n).find_map(|i| {
        let (pn, vals) = PROP_SCHEMAS[list[i] as usize];
        (pn == name).then(|| vals[idx[i] as usize])
    })
}

/// All `(name, value)` pairs of `state` in sorted property order.
pub fn state_properties(state: u16) -> Vec<(&'static str, &'static str)> {
    let (bid, idx, n) = value_indices(state);
    let list = schema_list(bid);
    (0..n)
        .map(|i| {
            let (pn, vals) = PROP_SCHEMAS[list[i] as usize];
            (pn, vals[idx[i] as usize])
        })
        .collect()
}

/// `state` with property `name` set to `value`; `None` if the block lacks the property or value.
pub fn with_property(state: u16, name: &str, value: &str) -> Option<u16> {
    let (bid, mut idx, n) = value_indices(state);
    let list = schema_list(bid);
    for i in 0..n {
        let (pn, vals) = PROP_SCHEMAS[list[i] as usize];
        if pn == name {
            idx[i] = vals.iter().position(|v| *v == value)? as u8;
            return Some(encode_indices(bid, &idx[..n]));
        }
    }
    None
}

/// Error from [`parse_block_state`], mirroring vanilla `BlockStateParser` failure modes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockStateParseError {
    UnknownBlock(String),
    UnknownProperty { block: String, property: String },
    InvalidValue { block: String, property: String, value: String },
    DuplicateProperty { block: String, property: String },
    Malformed,
}

/// Parse `[minecraft:]name[prop=value,...]`; unspecified properties keep the block's defaults.
pub fn parse_block_state(input: &str) -> Result<u16, BlockStateParseError> {
    let input = input.trim();
    let (base, props) = match input.find('[') {
        Some(i) => {
            let rest = &input[i + 1..];
            let Some(inner) = rest.strip_suffix(']') else {
                return Err(BlockStateParseError::Malformed);
            };
            (&input[..i], Some(inner))
        }
        None => (input, None),
    };
    let clean = base.strip_prefix("minecraft:").unwrap_or(base);
    let bid = block_id_by_name(clean).ok_or_else(|| BlockStateParseError::UnknownBlock(clean.to_string()))?;
    let mut state = block_def(bid).default_state;
    if let Some(props) = props {
        let mut seen: Vec<&str> = Vec::new();
        for kv in props.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (k, v) = kv.split_once('=').ok_or(BlockStateParseError::Malformed)?;
            let (k, v) = (k.trim(), v.trim());
            if seen.contains(&k) {
                return Err(BlockStateParseError::DuplicateProperty { block: clean.into(), property: k.into() });
            }
            seen.push(k);
            if !block_properties(bid).any(|p| p.name == k) {
                return Err(BlockStateParseError::UnknownProperty { block: clean.into(), property: k.into() });
            }
            state = with_property(state, k, v).ok_or_else(|| BlockStateParseError::InvalidValue {
                block: clean.into(),
                property: k.into(),
                value: v.into(),
            })?;
        }
    }
    Ok(state)
}

/// Vanilla-style `minecraft:name[prop=value,...]` (properties sorted by name).
pub fn state_to_string(state: u16) -> String {
    let def = block_def(state_to_block_id(state));
    let props = state_properties(state);
    if props.is_empty() {
        format!("minecraft:{}", def.name)
    } else {
        let inner: Vec<String> = props.iter().map(|(k, v)| format!("{k}={v}")).collect();
        format!("minecraft:{}[{}]", def.name, inner.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated::block_states::{BLOCK_MIN_STATE, BLOCK_STATE_NAMES};
    use crate::BLOCKS;

    #[test]
    fn tables_match_block_registry() {
        assert_eq!(BLOCK_STATE_NAMES.len(), BLOCKS.len());
        for (i, b) in BLOCKS.iter().enumerate() {
            assert_eq!(BLOCK_STATE_NAMES[i], b.name, "registry order mismatch at {i}");
            assert_eq!(BLOCK_MIN_STATE[i], b.min_state, "min_state mismatch for {}", b.name);
            let n: usize = block_properties(b.id).map(|p| p.values.len()).product();
            assert_eq!(b.min_state as usize + n - 1, b.max_state as usize, "state count for {}", b.name);
        }
    }

    #[test]
    fn roundtrip_every_state() {
        for b in BLOCKS.iter() {
            for st in b.min_state..=b.max_state {
                let s = state_to_string(st);
                assert_eq!(parse_block_state(&s), Ok(st), "roundtrip {s}");
            }
        }
    }

    #[test]
    fn known_states() {
        let st = parse_block_state("minecraft:oak_stairs[facing=east,half=bottom]").unwrap();
        assert_eq!(get_property(st, "facing"), Some("east"));
        assert_eq!(get_property(st, "half"), Some("bottom"));
        assert_eq!(get_property(st, "waterlogged"), Some("false"));
        assert!(matches!(
            parse_block_state("stone[foo=bar]"),
            Err(BlockStateParseError::UnknownProperty { .. })
        ));
    }
}
