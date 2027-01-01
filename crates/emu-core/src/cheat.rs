//! Cheat-code parsing shared by the console cores.
//!
//! The first supported format is the Game Boy GameShark byte-write code
//! (`01VVLLHH`): write `VV` to the byte address formed by the last two
//! bytes, which GameShark stores low-byte-first.

/// A byte written to an address once per frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ByteCheat {
    pub address: u32,
    pub value: u8,
}

/// Parse a Game Boy GameShark code (`01VVLLHH`) into a per-frame byte write.
pub fn parse_gb_gameshark(code: &str) -> Result<ByteCheat, String> {
    let hex: String = code.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 8 {
        return Err(format!("expected an 8-digit GameShark code, got {code:?}"));
    }
    let bytes: Vec<u8> = (0..4)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
        .collect();
    if bytes[0] != 0x01 {
        return Err(format!("unsupported GameShark code type {:02x}", bytes[0]));
    }
    Ok(ByteCheat {
        value: bytes[1],
        address: ((bytes[3] as u32) << 8) | bytes[2] as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gb_gameshark_byte_write() {
        let c = parse_gb_gameshark("01AB00C0").unwrap();
        assert_eq!(c.value, 0xAB);
        assert_eq!(c.address, 0xC000);
        let c = parse_gb_gameshark("01ff 34 d2").unwrap();
        assert_eq!(c.value, 0xFF);
        assert_eq!(c.address, 0xD234);
    }

    #[test]
    fn rejects_malformed_codes() {
        assert!(parse_gb_gameshark("AB00C0").is_err());
        assert!(parse_gb_gameshark("02AB00C0").is_err());
        assert!(parse_gb_gameshark("zz").is_err());
    }
}
