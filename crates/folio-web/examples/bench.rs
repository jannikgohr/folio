//! What the web view costs on a note of one megabyte: opening it, a typed
//! character and Enter, through the session and its offsets in UTF-16.
//! `--check` fails when a key costs more than its budget.

use std::time::{Duration, Instant};

use folio_web::Session;

fn large_note() -> String {
    let mut note = String::new();
    let mut n = 0;
    while note.len() < 1_000_000 {
        note.push_str(&format!(
            "## Section {n}\n\nA paragraph with **bold** and a [link](https://example.com/{n}), long enough to wrap around once on a narrow screen.\n\n- An item\n  - A nested item\n- [ ] A task\n\n"
        ));
        n += 1;
    }
    note
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

const KEY: Duration = Duration::from_millis(2);
const ENTER: Duration = Duration::from_millis(20);

fn main() {
    let check = std::env::args().any(|arg| arg == "--check");
    let note = large_note();
    // A shared CI runner stalls now and then, so the check fails only when
    // three rounds in a row are over budget.
    let rounds = if check { 3 } else { 1 };
    let fast = (0..rounds).any(|_| {
        let (key, enter) = measure(&note);
        key <= KEY && enter <= ENTER
    });
    if check && !fast {
        eprintln!("too slow: a key may cost {KEY:?} and Enter {ENTER:?}");
        std::process::exit(1);
    }
}

/// Opens the note and prints the medians of a typed character and Enter.
fn measure(note: &str) -> (Duration, Duration) {
    let started = Instant::now();
    let mut session = Session::open(note);
    let open = started.elapsed();

    let units = session.text().encode_utf16().count();
    let middle = units / 2;
    session.select(middle, middle).unwrap();
    let mut keys = Vec::new();
    for _ in 0..50 {
        let update = session.select(middle, middle).unwrap();
        let at = update.head;
        let started = Instant::now();
        session.input(at, at, "x", at + 1, at + 1).unwrap();
        keys.push(started.elapsed());
    }
    let mut enters = Vec::new();
    for _ in 0..10 {
        let started = Instant::now();
        session.command("enter").unwrap();
        enters.push(started.elapsed());
    }
    let mut outlines = Vec::new();
    for _ in 0..10 {
        let started = Instant::now();
        session.headings();
        outlines.push(started.elapsed());
    }
    let (key, enter, headings) = (median(keys), median(enters), median(outlines));
    println!("open {open:?}, key {key:?}, enter {enter:?}, headings {headings:?}");
    (key, enter)
}
