#![no_main]

use libfuzzer_sys::fuzz_target;
use tmolus::io::Format;

fuzz_target!(|text: &str| tmolus_fuzz::check(text, Format::Lhotse));
