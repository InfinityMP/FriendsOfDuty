//! RAP licence files: 16 bytes that become a content key ("klicensee").

use crate::keys::{Key16, KeySet};
use crate::{Result, bad};
use aes::cipher::{BlockDecrypt, KeyInit, generic_array::GenericArray};

/// The content key a RAP stands for.
pub fn klicensee(keys: &KeySet, rap: &[u8]) -> Result<Key16> {
    let Ok(rap) = Key16::try_from(rap) else {
        return bad(format!("a licence file is 16 bytes, this one is {}", rap.len()));
    };
    let pbox: Key16 = keys.get("rap.pbox")?;
    let (e1, e2): (Key16, Key16) = (keys.get("rap.e1")?, keys.get("rap.e2")?);
    let mut sorted = pbox;
    sorted.sort_unstable();
    if sorted.iter().enumerate().any(|(i, &p)| p as usize != i) {
        return bad("rap.pbox in the key file is not an order of the numbers 0 to 15");
    }
    // One block with a zero IV, so CBC is the plain block operation.
    let mut k = decrypt_block(&keys.get("rap.key")?, &rap);
    for _ in 0..5 {
        for i in 0..16 {
            k[i] ^= e1[i];
        }
        for i in (1..16).rev() {
            k[pbox[i] as usize] ^= k[pbox[i - 1] as usize];
        }
        let mut borrow = 0u8;
        for p in pbox.map(usize::from) {
            let v = k[p].wrapping_sub(borrow);
            if borrow != 1 || v != 0xFF {
                borrow = u8::from(v < e2[p]);
            }
            k[p] = v.wrapping_sub(e2[p]);
        }
    }
    Ok(k)
}

/// The key of the NPDRM layer: the content key opened with the console's own.
pub fn layer_key(keys: &KeySet, klicensee: &Key16) -> Result<Key16> {
    Ok(decrypt_block(&keys.get("npdrm.klic_key")?, klicensee))
}

fn decrypt_block(key: &Key16, block: &Key16) -> Key16 {
    let mut b = GenericArray::from(*block);
    aes::Aes128::new(&GenericArray::from(*key)).decrypt_block(&mut b);
    b.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::keys;

    #[test]
    fn different_licences_give_different_keys() {
        let k = keys();
        assert!(k.problems().is_empty());
        let (a, b) = (klicensee(&k, &[0; 16]).unwrap(), klicensee(&k, &[9; 16]).unwrap());
        assert_ne!(a, b);
        assert_eq!(a, klicensee(&k, &[0; 16]).unwrap());
    }

    #[test]
    fn wrong_sizes_and_tables_are_refused() {
        let mut k = keys();
        assert!(klicensee(&k, &[0; 256]).is_err());
        k.insert("rap.pbox", &[0; 16]);
        assert!(klicensee(&k, &[0; 16]).is_err());
    }
}
