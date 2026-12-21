//! `cargo run --release --example text -- in.pdf [page] [find]`: a page's text, and where a word is.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let doc = threers_pdf::Pdf::open(std::fs::read(&a[1]).unwrap()).unwrap();
    let page: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    let t = std::time::Instant::now();
    let text = doc.text(page);
    println!(
        "{} chars in {:?}\n{}",
        text.chars.len(),
        t.elapsed(),
        text.string.chars().take(1500).collect::<String>()
    );
    if let Some(q) = a.get(3) {
        for r in text.find(q) {
            println!("{q:?} at {r:?}: {:?}", text.rects(r));
        }
    }
}
