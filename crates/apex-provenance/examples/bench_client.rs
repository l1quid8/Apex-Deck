// Scratch only: stands in for the daemon and reads one ledger at a steady rate.
use std::{io::{BufRead, BufReader, Write}, os::unix::net::UnixStream, process::Command, time::{Duration, Instant}};
static PAD: &[u8] = include_bytes!(env!("BENCH_PAD"));
fn cpu(pid: &str) -> f64 {
    let out = Command::new("/bin/ps").args(["-o", "cputime=", "-p", pid]).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    text.trim().split(':').fold(0.0, |total, part| total * 60.0 + part.parse::<f64>().unwrap())
}
fn main() {
    let pid = std::env::args().nth(1).unwrap();
    let mut sum = 0u64; for chunk in PAD.chunks(4096) { sum += chunk[0] as u64; }
    let ask = || {
        let mut stream = UnixStream::connect(apex_provenance::SOCKET).unwrap();
        stream.write_all(b"{\"op\":\"read\",\"dataDir\":\"/bench\",\"name\":\"room-authority-v1.json\",\"nonce\":\"abababababababababababababababab\"}\n").unwrap();
        let mut line = String::new(); BufReader::new(stream).read_line(&mut line).unwrap(); line
    };
    println!("BENCH first reply {} (pad {sum})", &ask()[..90]);
    for (name, every) in [("0.4 a second", 2500u64), ("2 a second", 500), ("5 a second", 200)] {
        let (start, before, mut n, mut wait) = (Instant::now(), cpu(&pid), 0, Duration::ZERO);
        while start.elapsed() < Duration::from_secs(20) {
            let t = Instant::now(); let reply = ask(); wait += t.elapsed(); n += 1;
            assert!(!reply.contains("error"), "{reply}");
            std::thread::sleep(Duration::from_millis(every).saturating_sub(t.elapsed()));
        }
        let used = cpu(&pid) - before;
        println!("BENCH {name}: broker CPU {:.2}%, {n} requests, {:.1} ms CPU and {:.1} ms wait each", used / start.elapsed().as_secs_f64() * 100.0, used * 1000.0 / n as f64, wait.as_secs_f64() * 1000.0 / n as f64);
    }
}
