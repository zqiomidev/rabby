//! Bounded pipelined READ window assembly for the SFTP v3 client.
//!
//! The transport sends `window` independent `SSH_FXP_READ` requests in one
//! write batch and collects their responses before delivering ordered data.
//! This module holds the pure response-assembly logic so out-of-order replies,
//! EOF and protocol errors can be unit-tested without a live SSH server.

use super::protocol::*;
use crate::AdapterError;

/// Default number of outstanding READ requests per window (8 × 64 KiB = 512 KiB
/// in-flight cap, independent of the local file write buffer).
pub const DEFAULT_READ_WINDOW: usize = 8;

/// One decoded response packet belonging to a pipelined READ window.
#[derive(Debug, Clone)]
pub(crate) struct WindowResponse {
    pub(crate) kind: u8,
    pub(crate) payload: Vec<u8>,
}

impl WindowResponse {
    #[cfg(test)]
    pub(crate) fn new(kind: u8, id: u32, body: &[u8]) -> Self {
        let mut payload = Vec::with_capacity(4 + body.len());
        put_u32(&mut payload, id);
        payload.extend_from_slice(body);
        Self { kind, payload }
    }
}

/// Assemble `count` READ responses with request ids `base_id..base_id+count`
/// into ordered data chunks. `SSH_FXP_DATA` yields its bytes, `SSH_FXP_STATUS`
/// with `SSH_FX_EOF` yields an empty `Vec<u8>` (EOF marker), and any other
/// status/packet is a structured error. Out-of-range or duplicate ids are
/// rejected as `sftp_protocol_error`.
pub(crate) fn assemble_window(
    base_id: u32,
    count: usize,
    responses: Vec<WindowResponse>,
) -> Result<Vec<Vec<u8>>, AdapterError> {
    if responses.len() != count {
        return Err(sftp_err(
            "sftp_protocol_error",
            "incomplete SFTP READ response window",
        ));
    }
    let mut slots: Vec<Option<Vec<u8>>> = vec![None; count];
    for resp in responses {
        let resp_id = resp
            .payload
            .get(0..4)
            .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
            .ok_or_else(short_payload)?;
        let Some(idx) = resp_id.checked_sub(base_id).map(|d| d as usize) else {
            return Err(sftp_err(
                "sftp_protocol_error",
                "out-of-order SFTP response",
            ));
        };
        if idx >= count || slots[idx].is_some() {
            return Err(sftp_err(
                "sftp_protocol_error",
                "out-of-order SFTP response",
            ));
        }
        let data = match resp.kind {
            SSH_FXP_DATA => parse_data(&resp.payload)?,
            SSH_FXP_STATUS => {
                let status = parse_status(&resp.payload)?;
                if status.is_eof() {
                    Vec::new()
                } else {
                    return Err(status_to_error(&status));
                }
            }
            _ => {
                return Err(sftp_err(
                    "sftp_protocol_error",
                    "unexpected packet for read",
                ))
            }
        };
        slots[idx] = Some(data);
    }
    Ok(slots
        .into_iter()
        .map(|slot| slot.unwrap_or_default())
        .collect())
}

#[cfg(test)]
fn data_response(id: u32, data: &[u8]) -> WindowResponse {
    let mut body = Vec::new();
    put_bytes(&mut body, data);
    WindowResponse::new(SSH_FXP_DATA, id, &body)
}

#[cfg(test)]
fn status_response(id: u32, code: u32) -> WindowResponse {
    let mut body = Vec::new();
    put_u32(&mut body, code);
    put_str(&mut body, "");
    put_str(&mut body, "");
    WindowResponse::new(SSH_FXP_STATUS, id, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembles_out_of_order_responses_in_request_order() {
        let responses = vec![
            data_response(102, b"chunk2"),
            data_response(100, b"chunk0"),
            data_response(101, b"chunk1"),
            data_response(103, b"chunk3"),
        ];
        let out = assemble_window(100, 4, responses).unwrap();
        assert_eq!(out, vec![b"chunk0", b"chunk1", b"chunk2", b"chunk3"]);
    }

    #[test]
    fn eof_marker_stops_ordered_delivery() {
        let responses = vec![
            data_response(10, b"first"),
            status_response(11, SSH_FX_EOF),
            data_response(12, b"ignored-after-eof"),
        ];
        let out = assemble_window(10, 3, responses).unwrap();
        assert_eq!(
            out,
            vec![b"first".to_vec(), Vec::new(), b"ignored-after-eof".to_vec()]
        );
        // Transfer loop breaks on the first empty chunk, so trailing data is
        // never written; the window itself stays strictly ordered.
    }

    #[test]
    fn status_error_is_mapped_to_stable_code() {
        let responses = vec![
            data_response(1, b"a"),
            status_response(2, SSH_FX_PERMISSION_DENIED),
        ];
        let err = assemble_window(1, 2, responses).unwrap_err();
        assert_eq!(err.code(), "sftp_permission_denied");
    }

    #[test]
    fn rejects_duplicate_out_of_range_and_incomplete_ids() {
        let dup = vec![data_response(1, b"a"), data_response(1, b"b")];
        assert_eq!(
            assemble_window(1, 2, dup).unwrap_err().code(),
            "sftp_protocol_error"
        );
        let out_of_range = vec![data_response(1, b"a"), data_response(99, b"b")];
        assert_eq!(
            assemble_window(1, 2, out_of_range)
                .unwrap_err()
                .code(),
            "sftp_protocol_error"
        );
        let missing = vec![data_response(1, b"a")];
        assert_eq!(
            assemble_window(1, 2, missing).unwrap_err().code(),
            "sftp_protocol_error"
        );
    }
}
