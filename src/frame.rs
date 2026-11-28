//! Authenticated & encrypted TCP wire protocol (`TRP2`).
//!
//! Performs mutual HMAC-SHA256 challenge-response (zero token transmission on the wire)
//! before allocating payload buffers, followed by ChaCha20 + HMAC-SHA256 Encrypt-then-MAC.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use crate::crypto::{HmacSha256, SecretBytes, SessionKeys, chacha20_xor, ct_eq, hmac_parts, random_nonce32};
use crate::error::{Error, Result};
use crate::types::Data;

/// Default maximum permitted payload size per request or response (`16 MiB`).
pub const MAX_PAYLOAD_SIZE: usize = 16 * 1024 * 1024;
/// Maximum allowed secret token length (`1024` bytes).
pub const MAX_TOKEN_LEN: usize = 1024;

const MAGIC: &[u8; 4] = b"TRP2";
const STREAM_NONCE: [u8; 12] = [0u8; 12];

pub(crate) const STATUS_OK: u8 = 0;
pub(crate) const STATUS_UNAUTHORIZED: u8 = 1;
pub(crate) const STATUS_FORBIDDEN: u8 = 2;
pub(crate) const STATUS_BAD_REQUEST: u8 = 3;

pub(crate) fn validate_token(secret: Option<&SecretBytes>) -> Result<()> {
    if let Some(tok) = secret {
        let b = tok.as_bytes();
        if b.is_empty() {
            return Err(Error::InvalidToken("token must not be empty"));
        }
        if b.len() > MAX_TOKEN_LEN {
            return Err(Error::InvalidToken("token exceeds 1024 bytes"));
        }
    }
    Ok(())
}

pub(crate) fn client_exchange(
    stream: &mut TcpStream,
    secret: Option<&SecretBytes>,
    payload: &[u8],
    max_payload: usize,
) -> Result<Data> {
    if payload.len() > max_payload {
        return Err(Error::Protocol("payload exceeds maximum size".into()));
    }

    let c_nonce = random_nonce32()?;
    let has_tok = u8::from(secret.is_some());
    stream.write_all(MAGIC)?;
    stream.write_all(&[has_tok])?;
    stream.write_all(&c_nonce)?;
    stream.flush()?;

    let mut head = [0u8; 5];
    stream.read_exact(&mut head)?;
    if &head[0..4] != MAGIC {
        return Err(Error::Protocol("invalid server header".into()));
    }
    if head[4] == 0 {
        let mut code = [0u8; 1];
        stream.read_exact(&mut code)?;
        return match code[0] {
            STATUS_FORBIDDEN => Err(Error::ForbiddenPeer),
            STATUS_UNAUTHORIZED => Err(Error::Unauthorized),
            _ => Err(Error::Protocol("handshake rejected".into())),
        };
    }
    if head[4] != 1 {
        return Err(Error::Protocol("invalid server challenge flag".into()));
    }

    let mut s_nonce = [0u8; 32];
    let mut s_proof = [0u8; 32];
    stream.read_exact(&mut s_nonce)?;
    stream.read_exact(&mut s_proof)?;

    let secret_bytes = secret.map_or(&[][..], SecretBytes::as_bytes);
    let keys = SessionKeys::derive(secret_bytes, &c_nonce, &s_nonce);

    // Verify server knows the secret BEFORE transmitting any user payload.
    let expected_s = hmac_parts(&keys.s_auth, &[&c_nonce, &s_nonce]);
    if !ct_eq(&s_proof, &expected_s) {
        return Err(Error::Unauthorized);
    }

    let c_proof = hmac_parts(&keys.c_auth, &[&s_nonce, &c_nonce]);
    let mut ct = payload.to_vec();
    chacha20_xor(&keys.c2s_enc, &STREAM_NONCE, 1, &mut ct);
    let len_be = (ct.len() as u32).to_be_bytes();
    let tag = compute_frame_mac(&keys.c2s_mac, None, &len_be, &ct);

    stream.write_all(&c_proof)?;
    stream.write_all(&len_be)?;
    stream.write_all(&ct)?;
    stream.write_all(&tag)?;
    stream.flush()?;

    let mut rhead = [0u8; 5];
    stream.read_exact(&mut rhead)?;
    if &rhead[0..4] != MAGIC {
        return Err(Error::Protocol("invalid response header".into()));
    }
    let status = rhead[4];
    if status == STATUS_UNAUTHORIZED {
        return Err(Error::Unauthorized);
    }

    let mut rlen_be = [0u8; 4];
    stream.read_exact(&mut rlen_be)?;
    let rlen = u32::from_be_bytes(rlen_be) as usize;
    if rlen > max_payload {
        return Err(Error::Protocol("response exceeds maximum size".into()));
    }
    let mut rct = vec![0u8; rlen];
    let mut rtag = [0u8; 32];
    stream.read_exact(&mut rct)?;
    stream.read_exact(&mut rtag)?;

    let expected_rtag = compute_frame_mac(&keys.s2c_mac, Some(status), &rlen_be, &rct);
    if !ct_eq(&rtag, &expected_rtag) {
        return Err(Error::Protocol("response integrity verification failed".into()));
    }
    if status != STATUS_OK {
        return Err(Error::Protocol("server rejected request".into()));
    }

    chacha20_xor(&keys.s2c_enc, &STREAM_NONCE, 1, &mut rct);
    Ok(Data(rct))
}

pub(crate) fn server_reject_early(stream: &mut TcpStream, status: u8) {
    let _ = stream.write_all(MAGIC);
    let _ = stream.write_all(&[0u8, status]);
    let _ = stream.flush();
}

pub(crate) fn server_handle<F>(
    stream: &mut TcpStream,
    secret: Option<&SecretBytes>,
    io_timeout: Duration,
    max_payload: usize,
    run_handler: F,
) where
    F: FnOnce(Vec<u8>) -> Vec<u8>,
{
    let hs_timeout = io_timeout.min(Duration::from_secs(5));
    let _ = stream.set_read_timeout(Some(hs_timeout));
    let _ = stream.set_write_timeout(Some(hs_timeout));

    let mut hello = [0u8; 37];
    if stream.read_exact(&mut hello).is_err() || &hello[0..4] != MAGIC {
        return;
    }
    let client_has_tok = hello[4];
    if client_has_tok > 1 || (client_has_tok == 1) != secret.is_some() {
        server_reject_early(stream, STATUS_UNAUTHORIZED);
        return;
    }
    let c_nonce: [u8; 32] = hello[5..37].try_into().unwrap();
    let Ok(s_nonce) = random_nonce32() else {
        return;
    };

    let secret_bytes = secret.map_or(&[][..], SecretBytes::as_bytes);
    let keys = SessionKeys::derive(secret_bytes, &c_nonce, &s_nonce);
    let s_proof = hmac_parts(&keys.s_auth, &[&c_nonce, &s_nonce]);

    if stream.write_all(MAGIC).is_err()
        || stream.write_all(&[1u8]).is_err()
        || stream.write_all(&s_nonce).is_err()
        || stream.write_all(&s_proof).is_err()
        || stream.flush().is_err()
    {
        return;
    }

    // Verify client proof BEFORE reading payload length or allocating memory.
    let mut c_proof = [0u8; 32];
    if stream.read_exact(&mut c_proof).is_err() {
        return;
    }
    let expected_c = hmac_parts(&keys.c_auth, &[&s_nonce, &c_nonce]);
    if !ct_eq(&c_proof, &expected_c) {
        let _ = stream.write_all(MAGIC);
        let _ = stream.write_all(&[STATUS_UNAUTHORIZED]);
        let _ = stream.flush();
        return;
    }

    let _ = stream.set_read_timeout(Some(io_timeout));
    let _ = stream.set_write_timeout(Some(io_timeout));

    let mut len_be = [0u8; 4];
    if stream.read_exact(&mut len_be).is_err() {
        return;
    }
    let len = u32::from_be_bytes(len_be) as usize;
    if len > max_payload {
        send_encrypted_reply(stream, &keys, STATUS_BAD_REQUEST, &[]);
        return;
    }

    let mut ct = vec![0u8; len];
    let mut tag = [0u8; 32];
    if stream.read_exact(&mut ct).is_err() || stream.read_exact(&mut tag).is_err() {
        return;
    }

    let expected_tag = compute_frame_mac(&keys.c2s_mac, None, &len_be, &ct);
    if !ct_eq(&tag, &expected_tag) {
        send_encrypted_reply(stream, &keys, STATUS_BAD_REQUEST, &[]);
        return;
    }

    chacha20_xor(&keys.c2s_enc, &STREAM_NONCE, 1, &mut ct);
    let reply = run_handler(ct);
    if reply.len() > max_payload {
        send_encrypted_reply(stream, &keys, STATUS_BAD_REQUEST, &[]);
        return;
    }
    send_encrypted_reply(stream, &keys, STATUS_OK, &reply);
}

fn send_encrypted_reply(
    stream: &mut TcpStream,
    keys: &SessionKeys,
    status: u8,
    plain: &[u8],
) {
    let mut rct = plain.to_vec();
    chacha20_xor(&keys.s2c_enc, &STREAM_NONCE, 1, &mut rct);
    let rlen_be = (rct.len() as u32).to_be_bytes();
    let rtag = compute_frame_mac(&keys.s2c_mac, Some(status), &rlen_be, &rct);

    let _ = stream.write_all(MAGIC);
    let _ = stream.write_all(&[status]);
    let _ = stream.write_all(&rlen_be);
    let _ = stream.write_all(&rct);
    let _ = stream.write_all(&rtag);
    let _ = stream.flush();
}

fn compute_frame_mac(key: &[u8; 32], status: Option<u8>, len_be: &[u8; 4], ct: &[u8]) -> [u8; 32] {
    let mut mac = HmacSha256::new(key);
    if let Some(st) = status {
        mac.update(&[st]);
    }
    mac.update(len_be);
    mac.update(ct);
    mac.finalize()
}
