//! Stand-in "game" for testing launches: runs for N seconds (first arg), then exits.
fn main() {
    let secs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(10);
    println!("fake game running for {secs}s");
    std::thread::sleep(std::time::Duration::from_secs(secs));
}
