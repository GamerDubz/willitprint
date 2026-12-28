//! How long reading and checking take, without starting the program: cargo run --release --example time FILE...
use std::time::Instant;
fn main() {
    for f in std::env::args().skip(1) {
        let d = std::fs::read(&f).unwrap();
        let best = |g: &dyn Fn()| (0..5).map(|_| { let t = Instant::now(); g(); t.elapsed().as_secs_f64() * 1e3 }).fold(f64::MAX, f64::min);
        let p = willitprint::read(&d).unwrap();
        let read = best(&|| { std::hint::black_box(willitprint::read(&d).unwrap()); });
        let check = best(&|| { std::hint::black_box(willitprint::check(&p, &willitprint::Limits::of(&p.material))); });
        println!("{f}: {:.1} MB, {} lines, read {read:.1} ms, check {check:.1} ms", d.len() as f64 / 1e6, p.lines.len());
    }
}
