//! The parts of an existing workbook, changed by the fuzzer, are read.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let (_, parts) = heseb_fuzz::split(data);
    let xlsx = heseb_fuzz::zip_of(&parts);
    let _ = heseb::edit::inspect(&xlsx, &heseb_fuzz::limits());
});
