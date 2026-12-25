// Only the development Island launches this binary, with two connected socketpairs.
#[cfg(all(
    target_os = "macos",
    debug_assertions,
    not(feature = "dev-computer-use")
))]
#[tokio::main(flavor = "current_thread")]
async fn main() {
    use std::os::fd::AsFd;
    let inherit = |fd: std::os::fd::BorrowedFd<'_>| {
        let stream = std::os::unix::net::UnixStream::from(fd.try_clone_to_owned().ok()?);
        stream.peer_addr().ok()?;
        stream.set_nonblocking(true).ok()?;
        tokio::net::UnixStream::from_std(stream).ok()
    };
    if let (Some(app), Some(helper)) = (
        inherit(std::io::stdin().as_fd()),
        inherit(std::io::stdout().as_fd()),
    ) {
        match std::env::var_os("APEX_DRIVER_DEV_DATA") {
            Some(data) => apex_host::serve_live(app, helper, data.into()).await,
            None => apex_host::serve_practice(app, helper).await,
        }
    } else {
        std::process::exit(2);
    }
}

#[cfg(not(all(
    target_os = "macos",
    debug_assertions,
    not(feature = "dev-computer-use")
)))]
fn main() {
    std::process::exit(2);
}
