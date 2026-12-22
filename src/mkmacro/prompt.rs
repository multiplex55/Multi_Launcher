//! Thread-safe boundary between macro workers and the GUI prompt viewport.
use super::executor::{DiagnosticKind, ExecResult, ExecutionDiagnostic, RunControl};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptRequest {
    pub id: u64,
    pub title: String,
    pub prompt: String,
    pub default_value: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptResponse {
    Submitted(String),
    Cancelled,
}
pub trait PromptBackend: Send + Sync {
    fn supports_checked_prompts(&self) -> bool { false }
    fn prompt(&self, request: PromptRequest, control: &RunControl) -> ExecResult<PromptResponse>;
}

pub struct PendingPrompt {
    pub request: PromptRequest,
    lifetime: std::sync::Weak<()>,
    response: Option<mpsc::Sender<(u64, PromptResponse)>>,
}
impl PendingPrompt {
    /// A taken prompt is still owned by the exact execution that requested it.
    /// Stop, finish and reset invalidate it without consulting a new run.
    pub fn is_live(&self) -> bool {
        self.lifetime.strong_count() != 0
    }

    pub fn respond(mut self, response: PromptResponse) -> bool {
        self.response
            .take()
            .is_some_and(|tx| tx.send((self.request.id, response)).is_ok())
    }
}
pub struct PromptBroker {
    pending: Mutex<Option<PendingPrompt>>,
    repaint: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}
impl Default for PromptBroker {
    fn default() -> Self {
        Self {
            pending: Mutex::new(None),
            repaint: Mutex::new(None),
        }
    }
}
impl PromptBroker {
    /// Read-only admission check. An unavailable broker is treated as busy.
    pub fn has_pending(&self) -> bool {
        self.pending.lock().map_or(true, |pending| pending.is_some())
    }

    pub fn set_repaint(&self, callback: Arc<dyn Fn() + Send + Sync>) {
        *self.repaint.lock().unwrap() = Some(callback);
    }
    pub fn take_pending(&self) -> Option<PendingPrompt> {
        self.pending.lock().unwrap().take()
    }
    fn wake(&self) {
        let wake = self.repaint.lock().unwrap().clone();
        if let Some(wake) = wake { wake(); }
    }

    fn withdraw(&self, id: u64, lifetime: &std::sync::Weak<()>) {
        let mut p = self.pending.lock().unwrap();
        if p.as_ref().is_some_and(|p| p.request.id == id && p.lifetime.ptr_eq(lifetime)) {
            p.take();
        }
    }
}
impl PromptBackend for PromptBroker {
    fn supports_checked_prompts(&self) -> bool {
        self.repaint.lock().is_ok_and(|wake| wake.is_some())
    }

    fn prompt(&self, request: PromptRequest, control: &RunControl) -> ExecResult<PromptResponse> {
        let (tx, rx) = mpsc::channel();
        let lifetime = control.frontend_lifetime();
        let cancelled = || {
            self.withdraw(request.id, &lifetime);
            self.wake();
            ExecutionDiagnostic::new(DiagnosticKind::Cancelled,
                "input prompt cancelled because automation stopped")
        };
        if lifetime.strong_count() == 0 { return Err(cancelled()); }
        {
            let mut slot = self.pending.lock().unwrap();
            if slot.is_some() {
                return Err(ExecutionDiagnostic::new(
                    DiagnosticKind::Backend,
                    "another prompt is already active",
                )
                .context("backend", "prompt"));
            }
            *slot = Some(PendingPrompt {
                request: request.clone(),
                lifetime: lifetime.clone(),
                response: Some(tx),
            });
        }
        self.wake();
        loop {
            if lifetime.strong_count() == 0 { return Err(cancelled()); }
            match rx.recv_timeout(Duration::from_millis(20)) {
                _ if lifetime.strong_count() == 0 => return Err(cancelled()),
                Ok((id, response)) if id == request.id => return Ok(response),
                Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.withdraw(request.id, &lifetime);
                    return Err(ExecutionDiagnostic::new(
                        DiagnosticKind::Backend,
                        "prompt response channel disconnected",
                    )
                    .context("backend", "prompt"));
                }
            }
        }
    }
}
static BROKER: OnceLock<Arc<PromptBroker>> = OnceLock::new();
pub fn production_prompt_broker() -> Arc<PromptBroker> {
    BROKER
        .get_or_init(|| Arc::new(PromptBroker::default()))
        .clone()
}
static IDS: AtomicU64 = AtomicU64::new(1);
pub fn next_request_id() -> u64 {
    IDS.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod admission_tests {
    use super::*;

    #[test]
    fn pending_check_does_not_take_the_prompt() {
        let broker = PromptBroker::default();
        assert!(!broker.has_pending());
        let lifetime = Arc::new(());
        let (response, _receiver) = mpsc::channel();
        *broker.pending.lock().unwrap() = Some(PendingPrompt {
            request: PromptRequest { id: 1, title: String::new(), prompt: String::new(), default_value: String::new() },
            lifetime: Arc::downgrade(&lifetime), response: Some(response),
        });
        assert!(broker.has_pending());
        assert!(broker.take_pending().unwrap().is_live());
        assert!(!broker.has_pending());
    }
}

#[cfg(all(test, windows))]
mod manual_tests {
    /// Manual smoke procedure: hide/minimize the main launcher, run a macro
    /// containing Prompt for Input, verify the child viewport is focused and
    /// always-on-top, then exercise OK, Cancel, Escape, Enter, and native close.
    #[test]
    #[ignore = "manual Windows native-viewport smoke test"]
    fn prompt_remains_usable_while_launcher_is_hidden() {}
}
