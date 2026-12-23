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
        let planner = match std::env::args_os().skip(1).collect::<Vec<_>>().as_slice() {
            [] => false,
            [arg] if arg == "--planner" => true,
            _ => std::process::exit(2),
        };
        apex_host::serve_practice(app, helper, planner).await;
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
