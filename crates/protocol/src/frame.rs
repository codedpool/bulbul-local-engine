// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! `[u32 json_len LE][u32 payload_len LE][json][payload]`
//!
//! The payload carries audio as little-endian `f32` mono samples. Both lengths
//! are capped, so a corrupted stream can't cause unbounded allocation.

use std::io::{Read, Write};

/// Largest JSON part of a frame.
pub const MAX_JSON_BYTES: usize = 1 << 20;
/// Largest audio payload of a frame (about an hour of 16 kHz audio).
pub const MAX_PAYLOAD_BYTES: usize = 256 << 20;

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("reading or writing a message: {0}")]
    Io(#[from] std::io::Error),
    #[error("a message is too large or its header is invalid (json {json} bytes, payload {payload} bytes)")]
    BadSize { json: usize, payload: usize },
    #[error("the stream ended in the middle of a message")]
    Truncated,
    #[error("an unreadable message: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the audio payload isn't a whole number of samples")]
    BadAudio,
}

pub fn encode(json: &[u8], payload: &[u8]) -> Result<Vec<u8>, FrameError> {
    check(json.len(), payload.len())?;
    let mut out = Vec::with_capacity(8 + json.len() + payload.len());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(json);
    out.extend_from_slice(payload);
    Ok(out)
}

fn check(json: usize, payload: usize) -> Result<(), FrameError> {
    if json == 0 || json > MAX_JSON_BYTES || payload > MAX_PAYLOAD_BYTES {
        return Err(FrameError::BadSize { json, payload });
    }
    Ok(())
}

/// Splits an 8-byte header into its two lengths, refusing absurd ones.
pub fn parse_header(h: [u8; 8]) -> Result<(usize, usize), FrameError> {
    let json = u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize;
    let payload = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
    check(json, payload)?;
    Ok((json, payload))
}

/// Reads one frame. `Ok(None)` means the stream ended cleanly between frames.
pub fn read<R: Read>(r: &mut R) -> Result<Option<(Vec<u8>, Vec<u8>)>, FrameError> {
    let mut header = [0u8; 8];
    let mut got = 0;
    while got < header.len() {
        let n = r.read(&mut header[got..])?;
        if n == 0 {
            return if got == 0 { Ok(None) } else { Err(FrameError::Truncated) };
        }
        got += n;
    }
    let (json_len, payload_len) = parse_header(header)?;
    let mut json = vec![0u8; json_len];
    r.read_exact(&mut json)?;
    let mut payload = vec![0u8; payload_len];
    r.read_exact(&mut payload)?;
    Ok(Some((json, payload)))
}

pub fn write<W: Write>(w: &mut W, json: &[u8], payload: &[u8]) -> Result<(), FrameError> {
    w.write_all(&encode(json, payload)?)?;
    w.flush()?;
    Ok(())
}

pub fn samples_to_bytes(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

pub fn bytes_to_samples(bytes: &[u8]) -> Result<Vec<f32>, FrameError> {
    if bytes.len() % 4 != 0 {
        return Err(FrameError::BadAudio);
    }
    Ok(bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_round_trips() {
        let mut buf = Vec::new();
        write(&mut buf, b"{}", &[1, 2, 3]).unwrap();
        let (json, payload) = read(&mut buf.as_slice()).unwrap().unwrap();
        assert_eq!((json.as_slice(), payload.as_slice()), (&b"{}"[..], &[1u8, 2, 3][..]));
        assert!(read(&mut &[][..]).unwrap().is_none());
        assert!(matches!(read(&mut &buf[..5]), Err(FrameError::Truncated)));
    }

    #[test]
    fn absurd_sizes_are_refused() {
        let mut h = [0xffu8; 8];
        assert!(parse_header(h).is_err());
        h = [0; 8];
        assert!(parse_header(h).is_err());
    }
}
