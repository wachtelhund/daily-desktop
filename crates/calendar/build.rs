//! Embed an Info.plist (with `NSCalendarsFullAccessUsageDescription`) into the
//! crate's examples, so `cargo run -p daily-calendar --example dump` can show
//! the Calendar prompt. TCC refuses to prompt for a binary without the usage
//! string. The app bundle gets the same template via `scripts/bundle.sh`.

use std::path::PathBuf;

fn main() {
    let template = PathBuf::from("../../packaging/Info.plist.in");
    println!("cargo::rerun-if-changed={}", template.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let Ok(text) = std::fs::read_to_string(&template) else {
        println!("cargo::warning=packaging/Info.plist.in not found; examples get no Info.plist");
        return;
    };
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let plist = text
        .replace("@NAME@", "Daily calendar dump")
        .replace("@EXECUTABLE@", "dump")
        .replace("@BUNDLE_ID@", "app.daily.desktop.calendar-dump")
        .replace("@VERSION@", &version);
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("Info.plist");
    std::fs::write(&out, plist).expect("write Info.plist");
    println!(
        "cargo::rustc-link-arg-examples=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        out.display()
    );
}
