// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The checksums of a file the user asks for, and which of them a value someone gave is. A big
//! file is read on one thread and hashed on another, so disk and CPU work overlap.

use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use sha1::Sha1;
use sha2::{Digest as _, Sha256};

/// How much of a file a checksum reads at a time.
const HASH_BUFFER: usize = 1024 * 1024;
/// Buffers passed between the thread that reads a file and the one that hashes it.
const HASH_BUFFERS: usize = 3;
/// What a small file is read into at least, should it hold more than it was listed with.
const SMALL_BUFFER: usize = 64 * 1024;

/// A way to work out a checksum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Algorithm {
    /// SHA-256, what downloads are given with today.
    Sha256,
    /// SHA-1.
    Sha1,
    /// MD5.
    Md5,
    /// The CRC-32 zip files and many tools use.
    Crc32,
}

impl Algorithm {
    /// All of them, in the order they are offered.
    pub const ALL: [Self; 4] = [Self::Sha256, Self::Sha1, Self::Md5, Self::Crc32];

    /// Its name, the same in every language.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sha256 => "SHA-256",
            Self::Sha1 => "SHA-1",
            Self::Md5 => "MD5",
            Self::Crc32 => "CRC32",
        }
    }

    /// How many hex digits its values have.
    #[must_use]
    pub const fn digits(self) -> usize {
        match self {
            Self::Sha256 => 64,
            Self::Sha1 => 40,
            Self::Md5 => 32,
            Self::Crc32 => 8,
        }
    }

    /// The one whose values have this many hex digits.
    fn with_digits(digits: usize) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.digits() == digits)
    }

    fn hasher(self) -> Hasher {
        match self {
            Self::Sha256 => Hasher::Sha256(Sha256::new()),
            Self::Sha1 => Hasher::Sha1(Sha1::new()),
            Self::Md5 => Hasher::Md5(md5::Context::new()),
            Self::Crc32 => Hasher::Crc32(crc32fast::Hasher::new()),
        }
    }
}

/// A checksum being worked out.
enum Hasher {
    Sha256(Sha256),
    Sha1(Sha1),
    Md5(md5::Context),
    Crc32(crc32fast::Hasher),
}

impl Hasher {
    fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha256(hasher) => hasher.update(bytes),
            Self::Sha1(hasher) => hasher.update(bytes),
            Self::Md5(hasher) => hasher.consume(bytes),
            Self::Crc32(hasher) => hasher.update(bytes),
        }
    }

    /// The value, in lowercase hex.
    fn finish(self) -> String {
        match self {
            Self::Sha256(hasher) => crate::format::hex(&hasher.finalize()),
            Self::Sha1(hasher) => crate::format::hex(&hasher.finalize()),
            Self::Md5(hasher) => crate::format::hex(&*hasher.finalize()),
            Self::Crc32(hasher) => crate::format::hex(&hasher.finalize().to_be_bytes()),
        }
    }
}

/// The checksum given in `text`, as it was copied from wherever it was: which one it is, told by
/// its length, and its value in lowercase hex. The text may say more (`SHA256: …`, a line of a
/// checksum file with the file's name), and the value may be in capitals or in groups
/// (`9F 2C 61 …`). `None` when there is none in it.
#[must_use]
pub fn stated_in(text: &str) -> Option<(Algorithm, String)> {
    /// The longest group a value is written in.
    const GROUP: usize = 8;
    let mut found: Option<(Algorithm, String)> = None;
    // Of several, the longest: a file's name may be hex too, but hardly as long.
    let mut keep = |hex: &str| {
        if let Some(algorithm) = Algorithm::with_digits(hex.len())
            && (found.as_ref()).is_none_or(|(was, _)| was.digits() < algorithm.digits())
        {
            found = Some((algorithm, hex.to_ascii_lowercase()));
        }
    };
    // Groups of the same length after one another, put together.
    let (mut groups, mut size) = (String::new(), 0);
    let words = text.split(|c: char| !c.is_alphanumeric());
    for word in words.filter(|word| !word.is_empty()) {
        let hex = word.strip_prefix("0x").or_else(|| word.strip_prefix("0X"));
        let hex = hex.unwrap_or(word);
        let is_hex = !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
        if !is_hex || hex.len() != size {
            keep(&groups);
            groups.clear();
            size = 0;
        }
        if is_hex {
            keep(hex);
            if hex.len() <= GROUP {
                size = hex.len();
                groups.push_str(hex);
            }
        }
    }
    keep(&groups);
    found
}

/// The checksum of a file, in lowercase hex; `Ok(None)` when cancelled. `total` is its size as
/// listed, and `progress` gets the percent read whenever it changes. Background thread.
///
/// # Errors
/// When the file can't be opened or read to its end.
pub fn of_file(
    fs: &dyn crate::Fs,
    path: &Path,
    algorithm: Algorithm,
    total: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u8),
) -> std::io::Result<Option<String>> {
    let reader = fs.open_sequential(path)?;
    // Not worth a thread and its buffers, which many small files would each ask for.
    match usize::try_from(total) {
        Ok(size) if size < HASH_BUFFER => hash_small(reader, algorithm, size, cancel),
        _ => hash_reader(reader, algorithm, total, cancel, progress),
    }
}

/// Fills `buf` from `reader`; shorter only at the end of the data.
fn read_full(reader: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

/// The checksum of everything `reader` yields, about `size` bytes, on this thread alone.
fn hash_small(
    mut reader: impl Read,
    algorithm: Algorithm,
    size: usize,
    cancel: &AtomicBool,
) -> std::io::Result<Option<String>> {
    let mut hasher = algorithm.hasher();
    let mut buf = vec![0u8; size.max(SMALL_BUFFER)];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        match read_full(&mut reader, &mut buf)? {
            0 => return Ok(Some(hasher.finish())),
            n => hasher.update(&buf[..n]),
        }
    }
}

/// The checksum of everything `reader` yields. One thread reads into a few big buffers while this
/// one hashes the previous, so disk and CPU work overlap. `total` only scales `progress`.
fn hash_reader<R: Read + Send>(
    mut reader: R,
    algorithm: Algorithm,
    total: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u8),
) -> std::io::Result<Option<String>> {
    use std::sync::mpsc;
    type Filled = std::io::Result<(Vec<u8>, usize)>;
    std::thread::scope(|scope| {
        let (full_tx, full_rx) = mpsc::sync_channel::<Filled>(HASH_BUFFERS);
        let (free_tx, free_rx) = mpsc::channel::<Vec<u8>>();
        for _ in 0..HASH_BUFFERS {
            let _ = free_tx.send(vec![0u8; HASH_BUFFER]);
        }
        scope.spawn(move || {
            // Ends when the other side drops its channel ends (done, failed or cancelled).
            while let Ok(mut buf) = free_rx.recv() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                match read_full(&mut reader, &mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if full_tx.send(Ok((buf, n))).is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        let _ = full_tx.send(Err(err));
                        break;
                    }
                }
            }
        });
        let mut hasher = algorithm.hasher();
        let (mut read, mut shown) = (0u64, 0u8);
        // The reader hanging up (end of the file) ends the loop.
        while let Ok(filled) = full_rx.recv() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let (buf, n) = filled?;
            hasher.update(&buf[..n]);
            let _ = free_tx.send(buf);
            read += n as u64;
            let percent =
                u8::try_from((read * 100).checked_div(total).unwrap_or(0).min(99)).unwrap_or(99);
            if percent != shown {
                shown = percent;
                progress(percent);
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        Ok(Some(hasher.finish()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const ABC: [(Algorithm, &str); 4] = [
        (
            Algorithm::Sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (Algorithm::Sha1, "a9993e364706816aba3e25717850c26c9cd0d89d"),
        (Algorithm::Md5, "900150983cd24fb0d6963f7d28e17f72"),
        (Algorithm::Crc32, "352441c2"),
    ];

    fn expected(data: &[u8]) -> String {
        crate::format::hex(&Sha256::digest(data))
    }

    fn hash_with(algorithm: Algorithm, data: &[u8]) -> String {
        let cancel = AtomicBool::new(false);
        hash_reader(
            Cursor::new(data.to_vec()),
            algorithm,
            data.len() as u64,
            &cancel,
            &mut |_| {},
        )
        .expect("hashes")
        .expect("not cancelled")
    }

    fn hash(data: &[u8]) -> String {
        hash_with(Algorithm::Sha256, data)
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    #[test]
    fn known_vectors() {
        assert_eq!(
            hash(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let cancel = AtomicBool::new(false);
        for (algorithm, want) in ABC {
            assert_eq!(hash_with(algorithm, b"abc"), want);
            assert_eq!(want.len(), algorithm.digits());
            let small = hash_small(Cursor::new(b"abc"), algorithm, 3, &cancel);
            assert_eq!(small.unwrap().unwrap(), want);
        }
        // Its zeros in front stay: 8 digits.
        assert_eq!(hash_with(Algorithm::Crc32, b""), "00000000");
    }

    #[test]
    fn a_small_file_holding_more_than_it_was_listed_with_is_read_to_its_end() {
        let data = pattern(3 * SMALL_BUFFER + 5);
        let cancel = AtomicBool::new(false);
        let got = hash_small(Cursor::new(data.clone()), Algorithm::Sha256, 0, &cancel);
        assert_eq!(got.unwrap().unwrap(), expected(&data));
        let cancel = AtomicBool::new(true);
        let got = hash_small(Cursor::new(data), Algorithm::Sha256, 0, &cancel);
        assert_eq!(got.unwrap(), None);
    }

    #[test]
    fn a_stated_value_is_found_in_what_was_copied() {
        for (algorithm, value) in ABC {
            let found = Some((algorithm, value.to_owned()));
            let upper = value.to_uppercase();
            let name = algorithm.name();
            let pairs = |sep: &str| {
                let pairs: Vec<&str> = (0..value.len() / 2).map(|i| &value[i * 2..][..2]).collect();
                pairs.join(sep)
            };
            for text in [
                value.to_owned(),
                format!("  {upper}\r\n"),
                format!("{name}: {upper}"),
                format!("{name} (setup.exe) = {value}"),
                format!("{value} *setup-1.2.exe"),
                format!("{value}  deadbee.txt"),
                format!("0x{value}"),
                format!("{name}       {upper}       C:\\Users\\me\\setup.exe"),
                pairs(" "),
                pairs(":"),
                format!("{name}: {}", pairs("-").to_uppercase()),
            ] {
                assert_eq!(stated_in(&text), found, "{text}");
            }
        }
        // In groups as long as a CRC32 is.
        let grouped = "ba7816bf 8f01cfea 414140de 5dae2223 b00361a3 96177a9c b410ff61 f20015ad";
        assert_eq!(stated_in(grouped).unwrap().0, Algorithm::Sha256);
        // A file called like a CRC32 doesn't make another length of an MD5.
        let line = "900150983cd24fb0d6963f7d28e17f72  deadbeef.bin";
        assert_eq!(stated_in(line).unwrap().0, Algorithm::Md5);
    }

    #[test]
    fn what_is_no_value_of_these_is_none() {
        let sha512 = "ab".repeat(64);
        for text in ["", "  ", "setup.exe", "SHA256:", "abc", "xyz12345", &sha512] {
            assert_eq!(stated_in(text), None, "{text}");
        }
    }

    #[test]
    fn sizes_around_the_buffer_match_a_plain_hash() {
        for len in [
            0,
            1,
            HASH_BUFFER - 1,
            HASH_BUFFER,
            HASH_BUFFER + 1,
            2 * HASH_BUFFER,
            // More buffers than the pipeline holds, so they are recycled several times.
            (HASH_BUFFERS * 3) * HASH_BUFFER + 17,
        ] {
            let data = pattern(len);
            assert_eq!(hash(&data), expected(&data), "{len} bytes");
        }
    }

    /// A reader that returns a few bytes per call.
    struct Trickle(Cursor<Vec<u8>>);

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(4099);
            self.0.read(&mut buf[..n])
        }
    }

    /// [`hash_reader`] with SHA-256, of a size not known.
    fn sha256(
        reader: impl Read + Send,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u8),
    ) -> std::io::Result<Option<String>> {
        hash_reader(reader, Algorithm::Sha256, 0, cancel, progress)
    }

    #[test]
    fn short_reads_still_fill_the_buffers() {
        let data = pattern(HASH_BUFFER + 12345);
        let cancel = AtomicBool::new(false);
        let got = sha256(Trickle(Cursor::new(data.clone())), &cancel, &mut |_| {})
            .expect("hashes")
            .expect("not cancelled");
        assert_eq!(got, expected(&data));
    }

    #[test]
    fn progress_climbs_and_stays_below_100() {
        let data = pattern(5 * HASH_BUFFER);
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        hash_reader(
            Cursor::new(data.clone()),
            Algorithm::Md5,
            data.len() as u64,
            &cancel,
            &mut |p| seen.push(p),
        )
        .expect("hashes");
        assert!(!seen.is_empty());
        assert!(seen.windows(2).all(|w| w[0] < w[1]), "{seen:?}");
        assert!(seen.iter().all(|&p| p <= 99), "{seen:?}");
    }

    #[test]
    fn cancelled_before_start_gives_none() {
        let cancel = AtomicBool::new(true);
        let data = pattern(3 * HASH_BUFFER);
        let got = sha256(Cursor::new(data), &cancel, &mut |_| {}).expect("no error");
        assert_eq!(got, None);
    }

    #[test]
    fn cancelled_midway_gives_none() {
        let data = pattern(20 * HASH_BUFFER);
        let cancel = AtomicBool::new(false);
        let got = hash_reader(
            Cursor::new(data.clone()),
            Algorithm::Sha256,
            data.len() as u64,
            &cancel,
            &mut |_| cancel.store(true, Ordering::Relaxed),
        )
        .expect("no error");
        assert_eq!(got, None);
    }

    /// Serves some bytes, then fails.
    struct Breaks(usize);

    impl Read for Breaks {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0 == 0 {
                return Err(std::io::Error::other("disk gone"));
            }
            let n = buf.len().min(self.0);
            buf[..n].fill(7);
            self.0 -= n;
            Ok(n)
        }
    }

    #[test]
    fn a_read_error_is_returned() {
        let cancel = AtomicBool::new(false);
        let err = sha256(Breaks(HASH_BUFFER + 5), &cancel, &mut |_| {}).expect_err("fails");
        assert_eq!(err.to_string(), "disk gone");
        let err = hash_small(Breaks(5), Algorithm::Sha256, 5, &cancel).expect_err("fails");
        assert_eq!(err.to_string(), "disk gone");
    }
}
