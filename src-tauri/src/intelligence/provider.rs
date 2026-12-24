use super::types::{
    CompletionRequest, CompletionResponse, ConnectionTestResult, ProviderConfig, ProviderError,
    ProviderId, StreamEventPayload,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::watch;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type StreamCallback = Arc<dyn Fn(StreamEventPayload) + Send + Sync>;

/// Cancellation handle owned by the request manager.
#[derive(Clone)]
pub struct CancelHandle {
    tx: watch::Sender<bool>,
}

/// Read-only cancellation token passed into provider calls.
#[derive(Clone)]
pub struct CancelToken {
    rx: watch::Receiver<bool>,
}

pub fn cancellation_pair() -> (CancelHandle, CancelToken) {
    let (tx, rx) = watch::channel(false);
    (CancelHandle { tx }, CancelToken { rx })
}

impl CancelHandle {
    pub fn cancel(&self) {
        let _ = self.tx.send(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.tx.borrow()
    }
}

impl CancelToken {
    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    pub async fn cancelled(&mut self) {
        if *self.rx.borrow() {
            return;
        }
        if self.rx.wait_for(|val| *val).await.is_err() && !*self.rx.borrow() {
            // Sender was dropped without requesting cancellation; do not fire spuriously.
            std::future::pending::<()>().await;
        }
    }
}

/// Extensible LLM provider abstraction (implemented without `async-trait`
/// so providers remain object-safe `Arc<dyn LlmProvider>` with zero extra crates).
pub trait LlmProvider: Send + Sync {
    fn id(&self) -> ProviderId;
    fn display_name(&self) -> &'static str;

    fn test_connection<'a>(
        &'a self,
        config: &'a ProviderConfig,
        cancel: CancelToken,
    ) -> BoxFuture<'a, Result<ConnectionTestResult, ProviderError>>;

    fn complete<'a>(
        &'a self,
        config: &'a ProviderConfig,
        request: &'a CompletionRequest,
        cancel: CancelToken,
    ) -> BoxFuture<'a, Result<CompletionResponse, ProviderError>>;

    fn stream_complete<'a>(
        &'a self,
        config: &'a ProviderConfig,
        request: &'a CompletionRequest,
        cancel: CancelToken,
        on_event: StreamCallback,
    ) -> BoxFuture<'a, Result<CompletionResponse, ProviderError>>;
}
