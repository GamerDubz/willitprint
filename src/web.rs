//! What the web page calls. It writes a file to `room(len)`, calls `check()`, and reads `out(0)` (JSON),
//! `out(1)` (lines) and, for a model with a better way up, `out(2)` (an STL file turned that way).

use crate::{Limits, check_file, json::quote, view};
use std::cell::RefCell;

thread_local! {
    static IN: RefCell<Vec<u8>> = const { RefCell::new(vec![]) };
    static OUT: RefCell<[Vec<u8>; 3]> = const { RefCell::new([vec![], vec![], vec![]]) };
}

#[unsafe(no_mangle)]
pub extern "C" fn room(len: usize) -> *mut u8 {
    IN.with_borrow_mut(|v| {
        *v = vec![0; len];
        v.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn check() {
    let data = IN.take();
    OUT.set(match check_file(&data, |p| Ok(Limits::of(&p.material))) {
        Ok(c) => {
            let better = c.advice.as_ref().is_some_and(|a| a.best.is_some());
            [c.to_json().into(), view::pack(&c.print, &c.report), if better { c.turned().unwrap_or_default() } else { vec![] }]
        }
        Err(e) => [format!("{{\"error\":{}}}", quote(&e)).into(), vec![], vec![]],
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn out(i: usize) -> *const u8 {
    OUT.with_borrow(|o| o[i.min(2)].as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn len(i: usize) -> usize {
    OUT.with_borrow(|o| o[i.min(2)].len())
}
