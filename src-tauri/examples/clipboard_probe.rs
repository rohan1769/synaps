//! Dev probe: which clipboard path works on this desktop session?
//!   cargo run -p synapse-desktop --example clipboard_probe -- <set-image|set-text|get>
//! Linux only (it probes the X11/Wayland selection APIs).

#[cfg(not(target_os = "linux"))]
fn main() {
    println!("clipboard_probe is Linux-only");
}

#[cfg(target_os = "linux")]
fn main() {
    use std::borrow::Cow;
    let mode = std::env::args().nth(1).unwrap_or_default();
    let mut cb = match arboard::Clipboard::new() {
        Ok(c) => c,
        Err(e) => return println!("cannot open clipboard: {e}"),
    };
    use arboard::{GetExtLinux, LinuxClipboardKind, SetExtLinux};
    let until = std::time::Instant::now() + std::time::Duration::from_secs(6);
    match mode.as_str() {
        "set-image" => {
            let px: Vec<u8> = (0..6).flat_map(|i| [i * 40, 100, 200, 255]).collect();
            let img = arboard::ImageData { width: 3, height: 2, bytes: Cow::Owned(px) };
            println!("set-image: {:?}", cb.set().wait_until(until).image(img));
        }
        "set-text" => println!("set-text: {:?}", cb.set().wait_until(until).text("synapse-probe")),
        _ => {
            println!(
                "get text (clipboard): {:?}",
                cb.get()
                    .clipboard(LinuxClipboardKind::Clipboard)
                    .text()
                    .map(|t| t.chars().take(40).collect::<String>())
            );
            println!(
                "get image (clipboard): {:?}",
                cb.get().clipboard(LinuxClipboardKind::Clipboard).image().map(|i| (i.width, i.height))
            );
        }
    }
}
