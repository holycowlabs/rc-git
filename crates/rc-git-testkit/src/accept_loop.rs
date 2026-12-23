//! Stops the accept loop of a test server.

use std::net::TcpStream;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Wakes the accept loop on `port` with throwaway connections until its thread ends, then joins
/// it. The loop's stop flag must be set first. One connection is not enough: under load the
/// accept has been seen to miss it, and a plain join then waits forever. After 5 s it says
/// so on stderr and leaves the thread behind, so a test never hangs here.
#[expect(
    clippy::disallowed_methods,
    reason = "the test kit opens loopback connections to stop its own servers"
)]
#[expect(
    clippy::print_stderr,
    reason = "this runs in Drop, where a panic could abort the test run"
)]
pub(crate) fn stop(port: u16, thread: JoinHandle<()>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        drop(TcpStream::connect(("127.0.0.1", port)));
        let retry = Instant::now() + Duration::from_millis(100);
        while Instant::now() < retry {
            if thread.is_finished() {
                drop(thread.join());
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    eprintln!("test server on port {port} did not stop within 5 s, thread left behind");
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    #[test]
    fn a_missed_wake_up_connection_does_not_hang_the_stop() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let thread = std::thread::spawn(move || {
            let _missed = listener.accept();
            let _woken = listener.accept();
        });
        let (done, stopped) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            super::stop(port, thread);
            done.send(()).unwrap();
        });
        stopped
            .recv_timeout(std::time::Duration::from_secs(4))
            .expect("the second connection ends the loop");
    }
}
