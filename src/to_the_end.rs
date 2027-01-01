//! A change that goes on when whoever asked for it hangs up.
//!
//! The web server drops the work on a request whose caller is gone, wherever
//! that waits at the moment. For a change that is saved first and followed up
//! after, that could be in between.

/// Run `work` in a task of its own, and answer with what it comes to. Dropping
/// this leaves the work going.
pub(crate) async fn to_the_end<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
) -> T {
    match tokio::spawn(work).await {
        Ok(done) => done,
        Err(stopped) => match stopped.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            // Nobody cancels it but the end of the process, which ends this too.
            Err(_) => std::future::pending().await,
        },
    }
}
