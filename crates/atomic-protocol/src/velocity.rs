//! Modern player information forwarding of the Velocity proxy, version 1.
//!
//! The server asks on `velocity:player_info` during the login. The proxy answers with an HMAC-SHA256 and what it
//! covers: the version, the address of the player, their id, name and properties, such as the skin. Later versions
//! only add keys for signed chat, which is of no use here.

use crate::ids::login_cb;
use crate::types::{PacketReader, build_packet};
use bytes::Bytes;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::net::IpAddr;
use uuid::Uuid;

const CHANNEL: &str = "velocity:player_info";
const VERSION: i32 = 1;
const SIGNATURE: usize = 32;
/// More than any profile has. Mojang sends one property.
const MAX_PROPERTIES: i32 = 64;

/// What the proxy and the server both know. It never shows up in a log.
#[derive(Clone)]
pub struct Secret(Vec<u8>);

impl Secret {
    /// As Velocity reads its file: line breaks do not count. `None` if nothing is left.
    pub fn from_text(text: &str) -> Option<Self> {
        let secret: String = text.lines().collect();
        (!secret.trim().is_empty()).then(|| Self(secret.into_bytes()))
    }

    fn mac(&self) -> Hmac<Sha256> {
        Hmac::new_from_slice(&self.0).expect("HMAC takes keys of any length")
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Who the proxy says is joining.
#[derive(Debug, PartialEq, Eq)]
pub struct Forwarded {
    pub address: IpAddr,
    pub uuid: Uuid,
    pub username: String,
    pub properties: Vec<(String, String, Option<String>)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// Whoever connected is not a proxy that forwards, or this is the answer to something else.
    NoAnswer,
    /// Signed with another secret, or not by the proxy at all.
    Signature,
    /// The secret is right, but what it covers makes no sense.
    Content,
}

pub fn encode_request(id: i32) -> Bytes {
    build_packet(login_cb::CUSTOM_QUERY, None, |w| {
        w.write_varint(id);
        w.write_str(CHANNEL);
        w.write_u8(VERSION as u8);
    })
}

/// Reads the answer to the request with this id. Nothing of it counts unless the signature is right.
pub fn read_answer(packet: &[u8], id: i32, secret: &Secret) -> Result<Forwarded, Refused> {
    let mut r = PacketReader::new(packet);
    let answered = r.read_varint().is_ok_and(|answer| answer == id) && r.read_bool().unwrap_or(false);
    if !answered {
        return Err(Refused::NoAnswer);
    }
    let signature = r.read_bytes(SIGNATURE).map_err(|_| Refused::Signature)?;
    let data = r.read_bytes(r.remaining()).map_err(|_| Refused::Signature)?;
    let mut mac = secret.mac();
    mac.update(data);
    // Takes as long for a wrong one as for a right one.
    mac.verify_slice(signature).map_err(|_| Refused::Signature)?;
    read_player(data).ok_or(Refused::Content)
}

fn read_player(data: &[u8]) -> Option<Forwarded> {
    let mut r = PacketReader::new(data);
    if r.read_varint().ok()? != VERSION {
        return None;
    }
    let address = r.read_str(255).ok()?;
    // Java adds the network interface to some IPv6 addresses.
    let address = address.split('%').next()?.parse().ok()?;
    let uuid = r.read_uuid().ok()?;
    let username = r.read_str(16).ok()?;
    let count = r.read_varint().ok().filter(|count| (0..=MAX_PROPERTIES).contains(count))?;
    let mut properties = Vec::new();
    for _ in 0..count {
        let (name, value) = (r.read_str(32767).ok()?, r.read_str(32767).ok()?);
        let signature = if r.read_bool().ok()? { Some(r.read_str(32767).ok()?) } else { None };
        properties.push((name, value, signature));
    }
    Some(Forwarded { address, uuid, username, properties })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::PacketWriter;

    fn secret(text: &str) -> Secret {
        Secret::from_text(text).unwrap()
    }

    fn player(version: i32, address: &str) -> Vec<u8> {
        let mut w = PacketWriter::new();
        w.write_varint(version);
        w.write_str(address);
        w.write_uuid(Uuid::from_u128(7));
        w.write_str("Alice");
        w.write_varint(2);
        w.write_str("textures");
        w.write_str("skin");
        w.write_bool(true);
        w.write_str("signed");
        w.write_str("other");
        w.write_str("value");
        w.write_bool(false);
        w.buf.to_vec()
    }

    fn answer(id: i32, data: &[u8], secret: &Secret) -> Vec<u8> {
        let mut mac = secret.mac();
        mac.update(data);
        let mut w = PacketWriter::new();
        w.write_varint(id);
        w.write_bool(true);
        w.write_bytes(&mac.finalize().into_bytes());
        w.write_bytes(data);
        w.buf.to_vec()
    }

    #[test]
    fn a_signed_player_is_who_the_proxy_says() {
        let key = secret("key");
        let read = |address| read_answer(&answer(5, &player(1, address), &key), 5, &key).unwrap();
        let alice = read("203.0.113.9");
        assert_eq!(
            (alice.address, alice.uuid, &*alice.username),
            ("203.0.113.9".parse().unwrap(), Uuid::from_u128(7), "Alice")
        );
        let textures = ("textures".into(), "skin".into(), Some("signed".into()));
        assert_eq!(alice.properties, [textures, ("other".into(), "value".into(), None)]);
        assert_eq!(read("fe80:0:0:0:0:0:0:1%eth0").address, "fe80::1".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn nobody_gets_in_without_the_secret() {
        let key = secret("key");
        let good = answer(5, &player(1, "203.0.113.9"), &key);
        assert_eq!(read_answer(&good, 5, &secret("other")), Err(Refused::Signature));
        // Every single byte after the id and the flag is covered.
        for at in 2..good.len() {
            let mut changed = good.clone();
            changed[at] ^= 1;
            assert_eq!(read_answer(&changed, 5, &key), Err(Refused::Signature), "byte {at}");
        }
        for len in 0..good.len() {
            assert!(read_answer(&good[..len], 5, &key).is_err(), "{len} bytes");
        }
    }

    #[test]
    fn answers_to_something_else_do_not_count() {
        let key = secret("key");
        assert_eq!(read_answer(&answer(6, &player(1, "203.0.113.9"), &key), 5, &key), Err(Refused::NoAnswer));
        // What a client says that does not know the channel.
        assert_eq!(read_answer(&[5, 0], 5, &key), Err(Refused::NoAnswer));
        for data in [player(2, "203.0.113.9"), player(1, "nowhere"), Vec::new()] {
            assert_eq!(read_answer(&answer(5, &data, &key), 5, &key), Err(Refused::Content));
        }
    }

    #[test]
    fn a_secret_is_read_as_velocity_does() {
        assert_eq!(secret("abc\r\n").0, b"abc");
        assert_eq!(secret("ab\nc").0, b"abc");
        assert!(Secret::from_text(" \n").is_none());
        assert_eq!(format!("{:?}", secret("abc")), "Secret(..)");
    }
}
