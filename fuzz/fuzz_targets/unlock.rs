//! Bytes that may be an encrypted Office file are opened with a password.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = office_lock::is_locked(data);
    let _ = office_lock::unlock(data, "fuzz");
});
