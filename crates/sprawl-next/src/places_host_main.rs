#![allow(dead_code, unused_imports)]

#[path = "main.rs"]
mod preview;
pub(crate) use preview::*;

fn main() {
    places_host::run();
}
