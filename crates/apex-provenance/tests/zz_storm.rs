#![cfg(target_os = "linux")]
use apex_provenance::linux::launch::ExecGuard;
use std::{process::Command, time::{Duration, Instant}};
#[test]
fn storm() {
    for loops in [0, 1, 2, 4, 8, 16, 32, 64] {
        let mut command = Command::new("/bin/bash");
        command.args(["-c", &format!("for ((i=0;i<{loops};i++)); do (while :; do ( : ); done) & done; while :; do read -t 1 x; done")]);
        let guard = ExecGuard::spawn(command).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let (mut ok, mut failed, mut worst, mut sum) = (0, 0, Duration::ZERO, Duration::ZERO);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            let asked = Instant::now();
            match guard.lease() { Ok(_) => ok += 1, Err(_) => failed += 1 }
            worst = worst.max(asked.elapsed()); sum += asked.elapsed();
            std::thread::sleep(Duration::from_millis(5));
        }
        println!("BENCH {loops} forkers: ok {ok} failed {failed} worst {worst:?} mean {:?}", sum / (ok + failed));
    }
}
