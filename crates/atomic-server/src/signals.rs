//! What the operating system asks of the server.

/// Listens from the call on, and is done once somebody wants the server to stop, with what that was: Ctrl+C, `systemctl stop`, `docker stop`, or the
/// terminal that closes. Before the call, these end the process without a save.
#[cfg(unix)]
pub fn stop() -> impl Future<Output = &'static str> {
    use tokio::signal::unix::{signal, SignalKind};
    let listen = |kind| signal(kind).expect("failed to listen for a signal");
    let mut interrupt = listen(SignalKind::interrupt());
    let mut terminate = listen(SignalKind::terminate());
    // `nohup` ignores this one, so that the server stays when the terminal closes.
    let mut hangup = (!ignored(libc::SIGHUP)).then(|| listen(SignalKind::hangup()));
    async move {
        let hung_up = async {
            match &mut hangup {
                Some(hangup) => hangup.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = interrupt.recv() => "SIGINT",
            _ = terminate.recv() => "SIGTERM",
            _ = hung_up => "SIGHUP",
        }
    }
}

#[cfg(unix)]
fn ignored(signal: libc::c_int) -> bool {
    // SAFETY: Without a new action, this only writes the present one into `now`, for which zeros are a valid value.
    unsafe {
        let mut now: libc::sigaction = std::mem::zeroed();
        libc::sigaction(signal, std::ptr::null(), &mut now) == 0 && now.sa_sigaction == libc::SIG_IGN
    }
}

/// Listens from the call on, and is done once somebody wants the server to stop, with what that was. Windows ends the process a few seconds after the
/// window closes or the computer shuts down, even if the server is not done.
#[cfg(windows)]
pub fn stop() -> impl Future<Output = &'static str> {
    use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_shutdown};
    const FAILED: &str = "failed to listen for a signal";
    let (mut c, mut pause) = (ctrl_c().expect(FAILED), ctrl_break().expect(FAILED));
    let (mut close, mut shutdown) = (ctrl_close().expect(FAILED), ctrl_shutdown().expect(FAILED));
    async move {
        tokio::select! {
            _ = c.recv() => "Ctrl+C",
            _ = pause.recv() => "Ctrl+Break",
            _ = close.recv() => "the window was closed",
            _ = shutdown.recv() => "Windows shuts down",
        }
    }
}
