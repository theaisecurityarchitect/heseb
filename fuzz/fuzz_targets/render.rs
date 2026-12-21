//! A description in JSON becomes a workbook, or an error; what Heseb writes
//! it can read again.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(json) = std::str::from_utf8(data) else {
        return;
    };
    let limits = heseb_fuzz::limits();
    if let Ok(done) = heseb::render(json, &limits) {
        if let Err(e) = heseb::edit::inspect(&done.xlsx, &limits) {
            panic!("Heseb cannot read what it wrote: {e}");
        }
    }
});
