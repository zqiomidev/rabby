//! Blocking `session.wait` helpers (screen match, scrollback history match).

use std::time::Duration;

use rabby_ipc::BlockingConnection;
use rabby_protocol::{Request, Response};

use crate::dto::WaitMatch;
use crate::error::{unexpected_response, ClientError};
use crate::params::SessionWaitParams;
use crate::snapshot::{history_lines, snapshot_lines};
use crate::wait::find_line_match;

use super::BlockingClient;

impl BlockingClient {
    pub(super) fn wait_screen_match(
        &mut self,
        params: &SessionWaitParams,
        context_lines: usize,
    ) -> Result<Option<WaitMatch>, ClientError> {
        match self.call(Request::SessionSnapshot {
            session_id: params.session_id.clone(),
        })? {
            Response::Snapshot(snapshot) => {
                let lines = snapshot_lines(&snapshot);
                let Some(hit) = find_line_match(&lines, &params.text, context_lines, true) else {
                    return Ok(None);
                };
                Ok(Some(WaitMatch {
                    matched: true,
                    session_id: snapshot.session_id,
                    seq: snapshot.seq,
                    revision: snapshot.revision,
                    text: params.text.clone(),
                    matched_line: Some(hit.matched_line),
                    context: hit.context,
                    source: Some("screen".to_string()),
                }))
            }
            other => Err(unexpected_response("snapshot", &other)),
        }
    }

    pub(super) fn wait_history_lines(
        &mut self,
        session_id: &str,
    ) -> Result<(Vec<String>, u64, u64), ClientError> {
        match self.call(Request::SessionHistory {
            session_id: session_id.to_string(),
            max_lines: crate::client_async::WAIT_HISTORY_LINES,
        })? {
            Response::History(history) => {
                Ok((history_lines(&history), history.seq, history.revision))
            }
            other => Err(unexpected_response("history", &other)),
        }
    }

    pub(super) fn wait_history_match(
        &mut self,
        params: &SessionWaitParams,
        context_lines: usize,
    ) -> Result<Option<WaitMatch>, ClientError> {
        let (lines, seq, revision) = self.wait_history_lines(&params.session_id)?;
        let Some(hit) = find_line_match(&lines, &params.text, context_lines, true) else {
            return Ok(None);
        };
        Ok(Some(WaitMatch {
            matched: true,
            session_id: params.session_id.clone(),
            seq,
            revision,
            text: params.text.clone(),
            matched_line: Some(hit.matched_line),
            context: hit.context,
            source: Some("history".to_string()),
        }))
    }

    pub(super) fn open_wait_events(
        &self,
        session_id: &str,
        timeout: Duration,
    ) -> Option<BlockingConnection> {
        let connect_timeout = timeout.min(Duration::from_millis(500));
        if connect_timeout.is_zero() {
            return None;
        }
        let mut conn =
            BlockingConnection::connect_with_timeout(&self.socket, Some(connect_timeout)).ok()?;
        match conn.call(Request::SessionSetVisible {
            session_ids: vec![session_id.to_string()],
        }) {
            Ok(Response::Ok) => {
                conn.set_read_timeout(None);
                Some(conn)
            }
            _ => None,
        }
    }
}
