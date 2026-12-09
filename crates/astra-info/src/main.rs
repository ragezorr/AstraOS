use std::path::Path;

fn main() {
    let firmware = if Path::new("/sys/firmware/efi").is_dir() {
        "UEFI"
    } else {
        "BIOS"
    };

    println!("AstraOS {} ({firmware})", env!("CARGO_PKG_VERSION"));
}
