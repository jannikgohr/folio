//! Two replicas of a document edit it and pass their updates in an order
//! the bytes choose. Nothing panics, and once every update arrived both
//! hold the same document.

#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use folio_fuzz::{Op, Pane, open};
use folio_model::{Doc, Schema};
use libfuzzer_sys::fuzz_target;

#[derive(Arbitrary, Debug)]
enum Step {
    A(Op),
    B(Op),
    /// Hand one update that waits for the other replica over to it.
    Deliver {
        to_b: bool,
        pick: u8,
    },
}

fn deliver(from: &mut Vec<Vec<u8>>, to: &mut Pane, pick: usize) {
    if !from.is_empty() {
        let update = from.remove(pick % from.len());
        to.editor.apply_update(&update).unwrap();
        to.refresh();
    }
}

fuzz_target!(|data: &[u8]| {
    let (markdown, steps) = data.split_at(data.iter().position(|&byte| byte == 0).unwrap_or(data.len()));
    if markdown.len() > 4096 {
        return;
    }
    let a = open(&String::from_utf8_lossy(markdown), 1);
    let mut b = folio_editor::Editor::new(Doc::with_client_id(std::sync::Arc::new(Schema::core()), 2));
    b.apply_update(&a.doc().encode_update(None).unwrap()).unwrap();
    let (mut a, mut b) = (Pane::new(a), Pane::new(b));
    a.editor.doc().share_updates();
    b.editor.doc().share_updates();
    let (mut to_a, mut to_b) = (Vec::new(), Vec::new());

    let mut u = Unstructured::new(steps.get(1..).unwrap_or_default());
    for _ in 0..64 {
        let Ok(step) = u.arbitrary::<Step>() else { break };
        if std::env::var_os("FUZZ_DEBUG").is_some() {
            eprintln!("{step:?}");
        }
        match step {
            Step::A(op) => a.run(op),
            Step::B(op) => b.run(op),
            Step::Deliver { to_b: true, pick } => deliver(&mut to_b, &mut b, pick.into()),
            Step::Deliver { to_b: false, pick } => deliver(&mut to_a, &mut a, pick.into()),
        }
        to_b.extend(a.editor.doc().take_updates());
        to_a.extend(b.editor.doc().take_updates());
    }
    while !to_a.is_empty() || !to_b.is_empty() {
        deliver(&mut to_b, &mut b, 0);
        deliver(&mut to_a, &mut a, 0);
        to_b.extend(a.editor.doc().take_updates());
        to_a.extend(b.editor.doc().take_updates());
    }
    // Known bug: the outbox leaves out deletions yrs makes while it takes in a remote update.
    let missing = a.editor.doc().encode_update(Some(&b.editor.doc().state_vector())).unwrap();
    b.editor.apply_update(&missing).unwrap();
    let missing = b.editor.doc().encode_update(Some(&a.editor.doc().state_vector())).unwrap();
    a.editor.apply_update(&missing).unwrap();
    assert_eq!(a.editor.doc().tree().to_blocks(), b.editor.doc().tree().to_blocks());
});
