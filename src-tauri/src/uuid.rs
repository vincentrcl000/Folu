//! UUID v4。`uuid` crate 不可得，这里用 `SystemTime` 纳秒 + 进程内计数器 +
//! `splitmix64` 混洗生成 128 位，并置版本位 (4) 与变体位 (RFC 4122)。
//!
//! 这不是密码学随机数：它只保证**同一进程内不重复**且跨机器碰撞概率可忽略。
//! 用于主键足够；不可用于令牌、盐或密钥。

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Uuid {
    hi: u64,
    lo: u64,
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Uuid {
    pub fn new_v4() -> Uuid {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id() as u64;
        let mut hi = splitmix64(nanos ^ (n.wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ pid);
        let mut lo = splitmix64(hi ^ nanos.rotate_left(17) ^ n);
        // version = 4
        hi = (hi & 0xFFFF_FFFF_FFFF_0FFF) | 0x0000_0000_0000_4000;
        // variant = RFC 4122 (10xx)
        lo = (lo & 0x3FFF_FFFF_FFFF_FFFF) | 0x8000_0000_0000_0000;
        Uuid { hi, lo }
    }

    pub fn from_parts(hi: u64, lo: u64) -> Uuid {
        Uuid { hi, lo }
    }

    pub fn parts(self) -> (u64, u64) {
        (self.hi, self.lo)
    }

    pub fn as_bytes(self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(&self.hi.to_be_bytes());
        out[8..].copy_from_slice(&self.lo.to_be_bytes());
        out
    }

    pub fn from_bytes(b: [u8; 16]) -> Uuid {
        let mut hi = [0u8; 8];
        let mut lo = [0u8; 8];
        hi.copy_from_slice(&b[..8]);
        lo.copy_from_slice(&b[8..]);
        Uuid { hi: u64::from_be_bytes(hi), lo: u64::from_be_bytes(lo) }
    }

    pub fn parse(s: &str) -> Option<Uuid> {
        let hex: String = s.chars().filter(|c| *c != '-').collect();
        if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let mut b = [0u8; 16];
        for i in 0..16 {
            b[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(Uuid::from_bytes(b))
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let b = self.as_bytes();
        write!(
            f,
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
            b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
        )
    }
}

impl fmt::Debug for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self)
    }
}

impl std::str::FromStr for Uuid {
    type Err = ();
    fn from_str(s: &str) -> Result<Uuid, ()> {
        Uuid::parse(s).ok_or(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn generation_never_repeats() {
        let set: HashSet<Uuid> = (0..10_000).map(|_| Uuid::new_v4()).collect();
        assert_eq!(set.len(), 10_000);
    }

    #[test]
    fn string_roundtrip() {
        let u = Uuid::new_v4();
        assert_eq!(Uuid::parse(&u.to_string()).unwrap(), u);
    }

    #[test]
    fn version_and_variant_bits_are_rfc4122() {
        for _ in 0..100 {
            let s = Uuid::new_v4().to_string();
            assert_eq!(&s[14..15], "4", "version nibble: {s}");
            assert!("89ab".contains(&s[19..20]), "variant nibble: {s}");
        }
    }

    #[test]
    fn rejects_malformed() {
        assert!(Uuid::parse("").is_none());
        assert!(Uuid::parse("not-a-uuid").is_none());
        assert!(Uuid::parse("00000000-0000-0000-0000-zzzzzzzzzzzz").is_none());
    }
}
