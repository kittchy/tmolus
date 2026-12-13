#![no_main]

use libfuzzer_sys::fuzz_target;
use tmolus::uem::Uem;

fuzz_target!(|text: &str| {
    let _ = Uem::parse(text);
});
