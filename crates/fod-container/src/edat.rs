//! The header of an EDAT: which content it is, and whether a licence is the right one for it. The game's full version is
//! unlocked by one.

use crate::keys::Key16;
use crate::{Result, bad, be};
use cmac::{Cmac, Mac};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edat {
    pub content_id: String,
    pub licence: u32,
    header: [u8; 0xA0],
    header_hash: Key16,
}

impl Edat {
    pub fn parse(b: &[u8]) -> Result<Self> {
        if be::slice(b, 0, 4, "EDAT header")? != b"NPD\0" {
            return bad("this is not an EDAT file");
        }
        Ok(Self {
            content_id: be::cstr(b, 0x10, 0x31, "EDAT content ID")?,
            licence: be::u32(b, 8, "EDAT header")?,
            header: be::array(b, 0, "EDAT header")?,
            header_hash: be::array(b, 0xA0, "EDAT header")?,
        })
    }

    /// Whether this is the content key the file was made with.
    pub fn opens(&self, klicensee: &Key16) -> bool {
        let mut mac = <Cmac<aes::Aes128> as Mac>::new(klicensee.into());
        mac.update(&self.header);
        mac.verify(&self.header_hash.into()).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_told_from_another() {
        let mut b = vec![0u8; 0x100];
        b[..4].copy_from_slice(b"NPD\0");
        b[0x10..0x13].copy_from_slice(b"ABC");
        let mut mac = <Cmac<aes::Aes128> as Mac>::new(&[3; 16].into());
        mac.update(&b[..0xA0]);
        let tag = mac.finalize().into_bytes();
        b[0xA0..0xB0].copy_from_slice(&tag);
        let e = Edat::parse(&b).unwrap();
        assert_eq!(e.content_id, "ABC");
        assert!(e.opens(&[3; 16]) && !e.opens(&[4; 16]));
        assert!(Edat::parse(&b[..0x90]).is_err());
    }
}
