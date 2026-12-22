//! Loading, decryption, checksum handling and safe writing of save files.
//!
//! * PS4 saves decrypted with Apollo / Save Wizard are plain data and are
//!   edited as-is.
//! * PC `.sl2` saves of DS1R / DS2 / DS3 store each BND4 entry as
//!   `MD5(16) | IV(16) | AES-128-CBC(len u32 | data | pad)`. They are decrypted
//!   in place on load and re-encrypted + re-hashed on save.
//!   (DS2 uses standard PKCS#7 padding and no length prefix.)
//! * DS1R PS4 saves (after Apollo / Save Wizard) still carry a second layer:
//!   `IV(16) | AES-128-CBC(data) | MD5(IV + ciphertext)` with a fixed key.
//! * Sekiro PC entries are `MD5(16) | data`, handled by the checksum logic.

use aes::cipher::{generic_array::GenericArray, BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes128;
use anyhow::{bail, Context, Result};
use md5::{Digest, Md5};
use std::path::{Path, PathBuf};

/// Public PC SL2 keys (Dark Souls Remastered, Dark Souls II SotFS, Dark Souls III).
pub const PC_KEYS: [(&str, [u8; 16]); 3] = [
    ("DS1R", [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0xfe, 0xdc, 0xba, 0x98, 0x76, 0x54, 0x32, 0x10]),
    ("DS2", [0x59, 0x9f, 0x9b, 0x69, 0x96, 0x40, 0xa5, 0x52, 0x36, 0xee, 0x2d, 0x70, 0x83, 0x5e, 0xc7, 0x44]),
    ("DS3", [0xfd, 0x46, 0x4d, 0x69, 0x5e, 0x69, 0xa3, 0x9a, 0x10, 0xe3, 0x19, 0xa7, 0xac, 0xe8, 0xb7, 0xfa]),
];

/// Second encryption layer on DS1R PS4 saves (from alfizari/Dark-Souls-Remastered-Save-decrypt-PS4).
pub const DS1R_PS4_KEY: [u8; 16] = [0x20, 0xEC, 0x4B, 0x75, 0x19, 0xC2, 0xBD, 0x15, 0xE7, 0x0C, 0x1E, 0xE4, 0xB2, 0x04, 0xB8, 0xCB];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checksum {
    /// First 16 bytes of the region are MD5 of the rest.
    Md5Prefix,
    /// Last 16 bytes of the region are MD5 of everything before them.
    Md5Suffix,
    /// DS1R PS4 as exported decrypted by Apollo: IV(16) | plaintext | MD5(IV + AES-CBC(plaintext)).
    /// The data stays decrypted on disk, but the checksum covers the encrypted form,
    /// which Apollo recreates on import and the game verifies.
    Ds1rPs4Plain,
}

#[derive(Clone, Debug)]
pub struct Crypto {
    pub key_name: &'static str,
    key: [u8; 16],
    /// Offsets relative to the region start.
    iv_at: usize,
    ct_start: usize,
    ct_end: usize,
    payload_off: usize,
}

#[derive(Clone, Debug)]
pub struct Region {
    pub name: String,
    pub index: Option<usize>,
    pub start: usize,
    pub len: usize,
    pub checksum: Option<Checksum>,
    pub entropy: f64,
    pub crypto: Option<Crypto>,
}

impl Region {
    /// Where the game's own slot data begins inside this region.
    pub fn payload_start(&self) -> usize {
        match (&self.crypto, self.checksum) {
            (Some(c), _) => self.start + c.payload_off,
            (None, Some(Checksum::Md5Prefix | Checksum::Ds1rPs4Plain)) => self.start + 16,
            _ => self.start,
        }
    }

    /// End (exclusive) of the game's slot data inside this region.
    pub fn payload_end(&self, data: &[u8]) -> usize {
        let end = self.start + self.len;
        match (&self.crypto, self.checksum) {
            (Some(c), _) if c.payload_off == c.ct_start + 4 => {
                let len = u32::from_le_bytes(data[self.start + c.ct_start..self.start + c.ct_start + 4].try_into().unwrap()) as usize;
                (self.start + c.payload_off + len).min(end)
            }
            (Some(c), _) if c.iv_at == 16 => end - data[end - 1] as usize, // PKCS#7
            (Some(c), _) => self.start + c.ct_end,
            (None, Some(Checksum::Md5Suffix | Checksum::Ds1rPs4Plain)) => end - 16,
            _ => end,
        }
    }
}

pub struct SaveFile {
    pub path: PathBuf,
    /// Working image: what the editor shows and edits (decrypted where needed).
    pub data: Vec<u8>,
    /// Working image as loaded/last saved, to count and revert changes.
    pub original: Vec<u8>,
    /// Exact bytes read from disk, written as the backup.
    raw: Vec<u8>,
    pub regions: Vec<Region>,
    pub is_bnd4: bool,
}

impl SaveFile {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Self::from_bytes(path, raw)
    }

    pub fn from_bytes(path: &Path, raw: Vec<u8>) -> Result<Self> {
        if raw.is_empty() {
            bail!("file is empty");
        }
        let is_bnd4 = raw.starts_with(b"BND4");
        let mut data = raw.clone();
        let mut regions = detect_regions(&raw);
        for r in regions.iter_mut().filter(|r| r.index.is_some()) {
            if r.entropy > 7.5 {
                if let Some(c) = try_decrypt_entry(&mut data[r.start..r.start + r.len]) {
                    r.entropy = entropy(&data[r.start + c.ct_start..r.start + c.ct_end]);
                    r.crypto = Some(c);
                }
            }
        }
        if !is_bnd4 && regions[0].checksum == Some(Checksum::Md5Suffix) && regions[0].entropy > 7.5 {
            if let Some(c) = try_decrypt_ds1r_ps4(&mut data) {
                regions[0].name = "DS1R PS4 userdata".into();
                regions[0].crypto = Some(c);
            }
        }
        if !is_bnd4 && regions[0].checksum.is_none() && regions[0].crypto.is_none() && ds1r_ps4_plain_ok(&data) {
            regions[0].name = "DS1R PS4 userdata (Apollo-decrypted)".into();
            regions[0].checksum = Some(Checksum::Ds1rPs4Plain);
        }
        if regions.iter().any(|r| r.crypto.is_some()) {
            regions[0].entropy = entropy(&data);
        }
        Ok(SaveFile { path: path.to_path_buf(), original: data.clone(), data, raw, regions, is_bnd4 })
    }

    pub fn changed_bytes(&self) -> usize {
        self.data.iter().zip(&self.original).filter(|(a, b)| a != b).count()
    }

    /// Candidate character-slot data ranges: each BND4 entry, or the whole file.
    pub fn slots(&self) -> Vec<(usize, usize)> {
        let mut v: Vec<(usize, usize)> = self
            .regions
            .iter()
            .filter(|r| r.index.is_some() || !self.is_bnd4)
            .map(|r| (r.payload_start(), r.payload_end(&self.data)))
            .collect();
        v.dedup();
        v
    }

    pub fn encrypted_regions(&self) -> usize {
        self.regions.iter().filter(|r| r.crypto.is_some()).count()
    }

    pub fn warnings(&self) -> Vec<String> {
        let mut w = Vec::new();
        let name = self.path.file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        if name.starts_with("sdimg_") || name.ends_with(".bin") || name.ends_with(".pfs") {
            w.push("This looks like an ENCRYPTED PS4 export (sdimg_/.bin). Decrypt it with Apollo Save Tool or Save Wizard first, then open the decrypted file (e.g. userdata0000 / memory.dat).".into());
        }
        for r in &self.regions {
            if r.crypto.is_none() && r.len >= 4096 && r.entropy > 7.95 {
                w.push(format!(
                    "Region '{}' looks encrypted or compressed (entropy {:.2}/8). Scans will find nothing there.",
                    r.name, r.entropy
                ));
            }
        }
        w
    }

    /// Produce the bytes to write: re-encrypt PC entries, then refresh every
    /// checksum that was valid on load (inner entries first, whole file last).
    pub fn build_output(&self) -> (Vec<u8>, Vec<String>) {
        let mut out = self.data.clone();
        let mut log = Vec::new();
        for r in &self.regions {
            if let Some(c) = &r.crypto {
                let iv: [u8; 16] = out[r.start + c.iv_at..r.start + c.iv_at + 16].try_into().unwrap();
                cbc_encrypt(&mut out[r.start + c.ct_start..r.start + c.ct_end], &c.key, iv);
                log.push(format!("re-encrypted '{}'", r.name));
            }
        }
        let mut order: Vec<&Region> = self.regions.iter().collect();
        order.sort_by_key(|r| r.len);
        for r in order {
            let Some(kind) = r.checksum else { continue };
            let (s, e) = (r.start, r.start + r.len);
            match kind {
                Checksum::Md5Prefix => {
                    let h = Md5::digest(&out[s + 16..e]);
                    out[s..s + 16].copy_from_slice(&h);
                }
                Checksum::Md5Suffix => {
                    let h = Md5::digest(&out[s..e - 16]);
                    out[e - 16..e].copy_from_slice(&h);
                }
                Checksum::Ds1rPs4Plain => {
                    let h = ds1r_ps4_plain_md5(&out[s..e]);
                    out[e - 16..e].copy_from_slice(&h);
                }
            }
            log.push(format!("updated checksum of '{}'", r.name));
        }
        (out, log)
    }

    /// Verify in memory, back up the original once, write, and read back.
    pub fn save(&mut self) -> Result<String> {
        let (out, log) = self.build_output();
        // Checksum bytes are not part of what the user edits; take the new ones.
        for r in &self.regions {
            let (s, e) = (r.start, r.start + r.len);
            match r.checksum {
                Some(Checksum::Md5Prefix) => self.data[s..s + 16].copy_from_slice(&out[s..s + 16]),
                Some(Checksum::Md5Suffix | Checksum::Ds1rPs4Plain) => self.data[e - 16..e].copy_from_slice(&out[e - 16..e]),
                None => {}
            }
        }
        // Before touching the disk, prove the output decodes back to exactly what was edited.
        let reload = SaveFile::from_bytes(&self.path, out.clone())?;
        if reload.data != self.data || reload.encrypted_regions() != self.encrypted_regions() {
            bail!("refusing to save: the rebuilt file does not decode back to the edited data (nothing was written)");
        }
        let backup = backup_path(&self.path);
        if !backup.exists() {
            std::fs::write(&backup, &self.raw).context("writing backup")?;
        }
        // Every save also keeps the version it replaces, so any earlier state can be restored.
        crate::extras::snapshot(&self.path, &self.raw).context("writing history copy")?;
        std::fs::write(&self.path, &out).context("writing save")?;
        if std::fs::read(&self.path)? != out {
            bail!("verification failed: file on disk differs from what was written (backup: {})", backup.display());
        }
        self.raw = out;
        self.original = self.data.clone();
        let changed = log.iter().filter(|l| !l.starts_with("re-encrypted")).count();
        Ok(format!(
            "Saved and verified. Original backed up to {} ({} checksum(s) updated, {} entr(ies) re-encrypted).",
            backup.display(),
            changed,
            log.len() - changed
        ))
    }
}

pub fn backup_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".soulsave-backup");
    PathBuf::from(s)
}

pub fn entropy(data: &[u8]) -> f64 {
    let sample = &data[..data.len().min(1 << 16)];
    if sample.is_empty() {
        return 0.0;
    }
    let mut counts = [0usize; 256];
    for &b in sample {
        counts[b as usize] += 1;
    }
    let n = sample.len() as f64;
    counts.iter().filter(|&&c| c > 0).map(|&c| {
        let p = c as f64 / n;
        -p * p.log2()
    }).sum()
}

/// `entry` = MD5(16) | IV(16) | ciphertext. Decrypts the ciphertext in place
/// with whichever known key yields a valid plaintext.
fn try_decrypt_entry(entry: &mut [u8]) -> Option<Crypto> {
    if entry.len() < 64 || (entry.len() - 32) % 16 != 0 {
        return None;
    }
    let iv: [u8; 16] = entry[16..32].try_into().unwrap();
    for (name, key) in PC_KEYS {
        let mut pt = entry[32..].to_vec();
        cbc_decrypt(&mut pt, &key, iv);
        if entropy(&pt) > 7.5 {
            continue;
        }
        let n = pt.len();
        let len = u32::from_le_bytes(pt[..4].try_into().unwrap()) as usize;
        // DS1R / DS3: u32 length | data | pad
        let len_prefixed = len + 4 <= n && n - (len + 4) < 64;
        // DS2: data | PKCS#7 padding
        let p = pt[n - 1] as usize;
        let pkcs7 = (1..=16).contains(&p) && pt[n - p..].iter().all(|&b| b as usize == p);
        if len_prefixed || pkcs7 {
            entry[32..].copy_from_slice(&pt);
            let payload_off = if len_prefixed { 36 } else { 32 };
            return Some(Crypto { key_name: name, key, iv_at: 16, ct_start: 32, ct_end: entry.len(), payload_off });
        }
    }
    None
}

/// DS1R PS4: IV(16) | ciphertext | MD5(16).
fn try_decrypt_ds1r_ps4(file: &mut [u8]) -> Option<Crypto> {
    let n = file.len();
    if n < 64 || (n - 32) % 16 != 0 {
        return None;
    }
    let iv: [u8; 16] = file[..16].try_into().unwrap();
    let mut pt = file[16..n - 16].to_vec();
    cbc_decrypt(&mut pt, &DS1R_PS4_KEY, iv);
    if entropy(&pt) > 7.5 {
        return None;
    }
    file[16..n - 16].copy_from_slice(&pt);
    Some(Crypto { key_name: "DS1R PS4", key: DS1R_PS4_KEY, iv_at: 0, ct_start: 16, ct_end: n - 16, payload_off: 16 })
}

/// MD5(IV + AES-CBC-encrypt(plaintext)) for an Apollo-decrypted DS1R PS4 file.
fn ds1r_ps4_plain_md5(file: &[u8]) -> [u8; 16] {
    let n = file.len();
    let iv: [u8; 16] = file[..16].try_into().unwrap();
    let mut buf = Vec::with_capacity(n - 16);
    buf.extend_from_slice(&file[..n - 16]);
    cbc_encrypt(&mut buf[16..], &DS1R_PS4_KEY, iv);
    Md5::digest(&buf).into()
}

fn ds1r_ps4_plain_ok(file: &[u8]) -> bool {
    let n = file.len();
    n >= 64 && (n - 32) % 16 == 0 && ds1r_ps4_plain_md5(file) == file[n - 16..]
}

fn cbc_decrypt(buf: &mut [u8], key: &[u8; 16], iv: [u8; 16]) {
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut prev = iv;
    for block in buf.chunks_exact_mut(16) {
        let ct: [u8; 16] = block.try_into().unwrap();
        cipher.decrypt_block(GenericArray::from_mut_slice(block));
        for (b, p) in block.iter_mut().zip(prev) {
            *b ^= p;
        }
        prev = ct;
    }
}

fn cbc_encrypt(buf: &mut [u8], key: &[u8; 16], iv: [u8; 16]) {
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut prev = iv;
    for block in buf.chunks_exact_mut(16) {
        for (b, p) in block.iter_mut().zip(prev) {
            *b ^= p;
        }
        cipher.encrypt_block(GenericArray::from_mut_slice(block));
        prev = block.try_into().unwrap();
    }
}

fn detect_checksum(data: &[u8]) -> Option<Checksum> {
    if data.len() <= 32 {
        return None;
    }
    if Md5::digest(&data[16..]).as_slice() == &data[..16] {
        return Some(Checksum::Md5Prefix);
    }
    let n = data.len();
    if Md5::digest(&data[..n - 16]).as_slice() == &data[n - 16..] {
        return Some(Checksum::Md5Suffix);
    }
    None
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
}
fn u64_at(d: &[u8], o: usize) -> Option<u64> {
    d.get(o..o + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
}

fn utf16_name(d: &[u8], o: usize) -> Option<String> {
    let mut units = Vec::new();
    let mut i = o;
    while let Some(b) = d.get(i..i + 2) {
        let u = u16::from_le_bytes([b[0], b[1]]);
        if u == 0 || units.len() > 64 {
            break;
        }
        if !(0x20..0x7F).contains(&u) {
            return None;
        }
        units.push(u);
        i += 2;
    }
    String::from_utf16(&units).ok().filter(|s| !s.is_empty())
}

pub fn detect_regions(data: &[u8]) -> Vec<Region> {
    let mut regions = vec![Region {
        name: "whole file".into(),
        index: None,
        start: 0,
        len: data.len(),
        checksum: detect_checksum(data),
        entropy: entropy(data),
        crypto: None,
    }];
    if data.starts_with(b"BND4") {
        let count = u32_at(data, 0x0C).unwrap_or(0) as usize;
        let ehs = u64_at(data, 0x20).unwrap_or(0x20) as usize;
        let ehs = if (0x18..=0x40).contains(&ehs) { ehs } else { 0x20 };
        for i in 0..count.min(4096) {
            let h = 0x40 + i * ehs;
            let (Some(size), Some(off)) = (u64_at(data, h + 0x08), u32_at(data, h + 0x10)) else { break };
            let (size, off) = (size as usize, off as usize);
            if size == 0 || off.checked_add(size).map_or(true, |e| e > data.len()) {
                continue;
            }
            let name = u32_at(data, h + 0x14)
                .and_then(|n| utf16_name(data, n as usize))
                .unwrap_or_else(|| format!("entry {i}"));
            let slice = &data[off..off + size];
            regions.push(Region {
                name,
                index: Some(i),
                start: off,
                len: size,
                checksum: detect_checksum(slice),
                entropy: entropy(slice),
                crypto: None,
            });
        }
    }
    regions
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("soulsave-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    /// Build a one-entry PC-style SL2 around `payload`, encrypted with `key`.
    pub fn fake_sl2(payload: &[u8], key: &[u8; 16]) -> Vec<u8> {
        let mut plain = (payload.len() as u32).to_le_bytes().to_vec();
        plain.extend_from_slice(payload);
        while plain.len() % 16 != 0 {
            plain.push(0);
        }
        let mut entry = vec![0u8; 16];
        entry.extend((0..16u8).map(|i| i * 7 + 3)); // IV
        entry.extend_from_slice(&plain);
        let iv: [u8; 16] = entry[16..32].try_into().unwrap();
        cbc_encrypt(&mut entry[32..], key, iv);
        let h = Md5::digest(&entry[16..]);
        entry[..16].copy_from_slice(&h);
        let mut f = vec![0u8; 0x80];
        f[..4].copy_from_slice(b"BND4");
        f[0x0C..0x10].copy_from_slice(&1u32.to_le_bytes());
        f[0x20..0x28].copy_from_slice(&0x20u64.to_le_bytes());
        f[0x40..0x48].copy_from_slice(&[0x50, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        f[0x48..0x50].copy_from_slice(&(entry.len() as u64).to_le_bytes());
        f[0x50..0x54].copy_from_slice(&0x80u32.to_le_bytes());
        f.extend_from_slice(&entry);
        f
    }

    #[test]
    fn prefix_checksum_roundtrip() {
        let mut payload = vec![7u8; 1000];
        let h = Md5::digest(&payload);
        let mut file = h.to_vec();
        file.append(&mut payload);
        let p = tmp("userdata0000");
        std::fs::write(&p, &file).unwrap();
        let mut sf = SaveFile::load(&p).unwrap();
        assert_eq!(sf.regions[0].checksum, Some(Checksum::Md5Prefix));
        sf.data[500] = 42;
        sf.save().unwrap();
        let back = std::fs::read(&p).unwrap();
        assert_eq!(Md5::digest(&back[16..]).as_slice(), &back[..16]);
        assert!(backup_path(&p).exists());
        assert_eq!(std::fs::read(backup_path(&p)).unwrap()[500], 7);
    }

    #[test]
    fn ds1r_ps4_apollo_decrypted_checksum() {
        // IV | plaintext (len + data + PKCS#7) | MD5(IV + AES-CBC(plaintext)), as Apollo exports it.
        let mut f = vec![0u8; 16 + 0x1000 + 16];
        f[..16].copy_from_slice(&[0xC3; 16]);
        f[16..20].copy_from_slice(&0xFF0u32.to_le_bytes());
        f[0x40..0x48].copy_from_slice(b"Moansalt");
        let n = f.len();
        let h = ds1r_ps4_plain_md5(&f);
        f[n - 16..].copy_from_slice(&h);
        let p = tmp("ds1r_apollo");
        std::fs::write(&p, &f).unwrap();
        let mut sf = SaveFile::load(&p).unwrap();
        assert_eq!(sf.regions[0].checksum, Some(Checksum::Ds1rPs4Plain));
        assert_eq!(sf.slots(), vec![(16, n - 16)]);
        sf.data[0x100] = 0x63;
        sf.save().unwrap();
        let out = std::fs::read(&p).unwrap();
        assert_eq!(out[0x100], 0x63, "data stays decrypted");
        assert_eq!(out[n - 16..], ds1r_ps4_plain_md5(&out), "checksum covers the encrypted form");
        assert_ne!(out[n - 16..], f[n - 16..]);
    }

    #[test]
    fn ds2_pkcs7_entry_and_ds1r_ps4_layer() {
        // DS2 PC: no length prefix, PKCS#7 padding.
        let payload: Vec<u8> = (0..4000u32).map(|i| (i % 40) as u8).collect();
        let mut plain = payload.clone();
        let pad = 16 - plain.len() % 16;
        plain.extend(std::iter::repeat(pad as u8).take(pad));
        let mut entry = vec![0u8; 16];
        entry.extend((0..16u8).map(|i| i ^ 0x5A));
        entry.extend_from_slice(&plain);
        let iv: [u8; 16] = entry[16..32].try_into().unwrap();
        cbc_encrypt(&mut entry[32..], &PC_KEYS[1].1, iv);
        let c = try_decrypt_entry(&mut entry).unwrap();
        assert_eq!(c.key_name, "DS2");
        assert_eq!(c.payload_off, 32);
        assert_eq!(&entry[32..32 + payload.len()], &payload[..]);

        // DS1R PS4: IV | ct | MD5(IV + ct)
        let mut f: Vec<u8> = (0..16u8).collect();
        f.extend(payload.iter().take(3200));
        let iv: [u8; 16] = f[..16].try_into().unwrap();
        cbc_encrypt(&mut f[16..], &DS1R_PS4_KEY, iv);
        let h = Md5::digest(&f);
        f.extend_from_slice(&h);
        let p = tmp("USERDATA00");
        std::fs::write(&p, &f).unwrap();
        let mut sf = SaveFile::load(&p).unwrap();
        assert_eq!(sf.regions[0].crypto.as_ref().unwrap().key_name, "DS1R PS4");
        assert_eq!(&sf.data[16..48], &payload[..32]);
        sf.data[100] = 0xEE;
        sf.save().unwrap();
        let raw = std::fs::read(&p).unwrap();
        let n = raw.len();
        assert_eq!(Md5::digest(&raw[..n - 16]).as_slice(), &raw[n - 16..]);
        assert_eq!(SaveFile::load(&p).unwrap().data[100], 0xEE);
    }

    #[test]
    fn pc_sl2_decrypt_edit_reencrypt() {
        let payload: Vec<u8> = (0..5000u32).flat_map(|i| (i % 50).to_le_bytes()).collect();
        let key = PC_KEYS[2].1;
        let p = tmp("DS30000.sl2");
        std::fs::write(&p, fake_sl2(&payload, &key)).unwrap();
        let mut sf = SaveFile::load(&p).unwrap();
        assert_eq!(sf.encrypted_regions(), 1);
        let r = sf.regions[1].clone();
        assert_eq!(r.crypto.as_ref().unwrap().key_name, "DS3");
        let ps = r.payload_start();
        assert_eq!(&sf.data[ps..ps + 16], &payload[..16]);
        sf.data[ps + 8] = 99;
        sf.save().unwrap();
        let again = SaveFile::load(&p).unwrap();
        assert_eq!(again.data[ps + 8], 99);
        let raw = std::fs::read(&p).unwrap();
        let entry = &raw[r.start..r.start + r.len];
        assert_eq!(Md5::digest(&entry[16..]).as_slice(), &entry[..16], "entry MD5 must be refreshed");
    }
}

#[cfg(test)]
mod fixture {
    /// `SOULSAVE_FIXTURE=/path cargo test write_fixture` writes a fake encrypted
    /// DS3 PC save with a character and an inventory, for end-to-end CLI checks.
    #[test]
    fn write_fixture() {
        let Ok(path) = std::env::var("SOULSAVE_FIXTURE") else { return };
        let mut p = vec![0x11u8; 0x20000];
        let put = |p: &mut Vec<u8>, o: usize, v: u32| p[o..o + 4].copy_from_slice(&v.to_le_bytes());
        let base = 0x1000;
        for (o, v) in [0x00usize, 0x04, 0x08, 0x0C, 0x10, 0x14, 0x18, 0x1C, 0x28].iter().zip([27u32, 12, 25, 18, 18, 10, 9, 7, 15]) {
            put(&mut p, base + o, v); // sum 141 -> SL 52
        }
        put(&mut p, base + 0x2C, 52);
        put(&mut p, base + 0x30, 12345);
        put(&mut p, base + 0x34, 98765);
        for (i, c) in "Ashen One\0".encode_utf16().enumerate() {
            p[base + 0x44 + i * 2..base + 0x46 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        let inv = 0x8000;
        for (k, (id, q)) in [(0x4000_0000u32 | 500, 2u32), (0x4000_0000 | 150, 1), (0x4000_0000 | 117, 1), (0x4000_0000 | 1003, 1), (6320000, 1), (6320005, 1), (0x2000_0000 | 20000, 1)].iter().enumerate() {
            let o = inv + k * 16;
            put(&mut p, o, if id >> 28 == 4 { 0xB000_0000 | (id & 0x0FFF_FFFF) } else { 0x8080_0000 + k as u32 });
            put(&mut p, o + 4, *id);
            put(&mut p, o + 8, *q);
            put(&mut p, o + 12, k as u32);
        }
        std::fs::write(path, super::tests::fake_sl2(&p, &super::PC_KEYS[2].1)).unwrap();
    }
}
