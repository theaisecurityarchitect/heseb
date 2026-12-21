//! Changes asked for in JSON are made to an existing workbook whose parts
//! the fuzzer changed too. A workbook Heseb could read it can read again
//! after the change; parts it does not need it leaves as they are, even
//! broken ones.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let (head, parts) = heseb_fuzz::split(data);
    let Ok(json) = std::str::from_utf8(head) else {
        return;
    };
    let xlsx = heseb_fuzz::zip_of(&parts);
    let limits = heseb_fuzz::limits();
    if let Ok(done) = heseb::edit::edit(&xlsx, json, &limits) {
        if heseb::edit::inspect(&xlsx, &limits).is_err() {
            return;
        }
        if let Err(e) = heseb::edit::inspect(&done.xlsx, &limits) {
            panic!("Heseb cannot read what it changed: {e}");
        }
    }
});
