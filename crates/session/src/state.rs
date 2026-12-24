//! Session state machine from docs/02 §4.1.
//!
//! Local PTY has no independent transport layer: `Starting -> Connected`,
//! and process exit goes straight to `Closed` (never `Reconnecting`).

use dotterm_protocol::SessionState as ProtoState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Starting,
    Connected,
    Disconnected,
    Reconnecting,
    Failed,
    Closed,
}

impl SessionState {
    /// Allowed transitions matching the diagrams in docs/02 §4.1.
    pub fn can_transition(self, next: Self) -> bool {
        use SessionState::*;
        matches!(
            (self, next),
            (Starting, Connected)
                | (Starting, Failed)
                | (Starting, Closed)
                | (Connected, Disconnected)
                | (Connected, Closed)
                | (Disconnected, Reconnecting)
                | (Disconnected, Closed)
                | (Reconnecting, Connected)
                | (Reconnecting, Failed)
                | (Reconnecting, Closed)
                // Explicit manual retry from Failed/Disconnected (session.reconnect).
                | (Failed, Reconnecting)
                | (Failed, Closed)
        )
    }

    pub fn is_terminal(self) -> bool {
        self == Self::Closed
    }

    pub fn to_protocol(self) -> ProtoState {
        match self {
            Self::Starting => ProtoState::Starting,
            Self::Connected => ProtoState::Connected,
            Self::Disconnected => ProtoState::Disconnected,
            Self::Reconnecting => ProtoState::Reconnecting,
            Self::Failed => ProtoState::Failed,
            Self::Closed => ProtoState::Closed,
        }
    }
}

impl From<ProtoState> for SessionState {
    fn from(value: ProtoState) -> Self {
        match value {
            ProtoState::Starting => Self::Starting,
            ProtoState::Connected => Self::Connected,
            ProtoState::Disconnected => Self::Disconnected,
            ProtoState::Reconnecting => Self::Reconnecting,
            ProtoState::Failed => Self::Failed,
            ProtoState::Closed => Self::Closed,
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("invalid session state transition: {from:?} -> {to:?}")]
pub struct StateTransitionError {
    pub from: SessionState,
    pub to: SessionState,
}

#[derive(Debug, Clone)]
pub struct StateMachine {
    state: SessionState,
}

impl Default for StateMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl StateMachine {
    pub fn new() -> Self {
        Self {
            state: SessionState::Starting,
        }
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    pub fn transition(&mut self, next: SessionState) -> Result<SessionState, StateTransitionError> {
        if !self.state.can_transition(next) {
            return Err(StateTransitionError {
                from: self.state,
                to: next,
            });
        }
        self.state = next;
        Ok(next)
    }

    /// Idempotent close: closing an already closed session is allowed.
    pub fn close(&mut self) -> SessionState {
        if self.state != SessionState::Closed {
            self.state = SessionState::Closed;
        }
        self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_local_pty_lifecycle() {
        let mut sm = StateMachine::new();
        assert_eq!(sm.state(), SessionState::Starting);
        assert_eq!(sm.transition(SessionState::Connected).unwrap(), SessionState::Connected);
        assert_eq!(sm.transition(SessionState::Disconnected).unwrap(), SessionState::Disconnected);
        assert_eq!(sm.transition(SessionState::Reconnecting).unwrap(), SessionState::Reconnecting);
        assert_eq!(sm.transition(SessionState::Connected).unwrap(), SessionState::Connected);
        assert_eq!(sm.transition(SessionState::Closed).unwrap(), SessionState::Closed);
        assert_eq!(sm.close(), SessionState::Closed);
    }

    #[test]
    fn invalid_transitions_are_rejected() {
        let mut sm = StateMachine::new();
        assert!(sm.transition(SessionState::Reconnecting).is_err());
        assert!(sm.transition(SessionState::Disconnected).is_err());
        sm.transition(SessionState::Connected).unwrap();
        assert!(sm.transition(SessionState::Reconnecting).is_err());
        assert!(sm.transition(SessionState::Starting).is_err());
        sm.transition(SessionState::Closed).unwrap();
        assert!(sm.transition(SessionState::Connected).is_err());
    }

    #[test]
    fn starting_failed_closed_path() {
        let mut sm = StateMachine::new();
        sm.transition(SessionState::Failed).unwrap();
        assert!(sm.transition(SessionState::Connected).is_err());
        sm.transition(SessionState::Closed).unwrap();
        assert_eq!(sm.state().to_protocol(), dotterm_protocol::SessionState::Closed);
    }
}
