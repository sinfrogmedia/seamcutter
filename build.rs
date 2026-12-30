//! Gives the program its icon in Windows. That is normally done with a resource
//! compiler, which a plain rustup install doesn't have, so the little object
//! file that it would make is written here.

use std::path::Path;

const ICON: u32 = 3;
const ICON_GROUP: u32 = 14;
const ENGLISH: u32 = 0x409;
/// Marks an offset that leads to another directory.
const DEEPER: u32 = 1 << 31;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=assets/logo.ico");
    let target = |key: &str| std::env::var(format!("CARGO_CFG_TARGET_{key}")).unwrap_or_default();
    if target("OS") != "windows" || target("ARCH") != "x86_64" {
        return;
    }
    let ico = std::fs::read("assets/logo.ico").unwrap();
    let file = Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("icon.o");
    std::fs::write(&file, object(&ico)).unwrap();
    println!("cargo::rustc-link-arg-bins={}", file.display());
}

fn object(ico: &[u8]) -> Vec<u8> {
    let short = |at: usize| u16::from_le_bytes(ico[at..at + 2].try_into().unwrap());
    let long = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    let count = short(4) as usize;
    // The group is the header of the file, but with numbers instead of places.
    let mut group = ico[..6].to_vec();
    let mut items = Vec::new();
    for i in 0..count {
        let entry = 6 + i * 16;
        let (size, place) = (long(entry + 8), long(entry + 12));
        group.extend(&ico[entry..entry + 12]);
        group.extend((i as u16 + 1).to_le_bytes());
        items.push((ICON, i as u32 + 1, &ico[place..place + size]));
    }
    items.push((ICON_GROUP, 1, &group[..]));

    // Directories: of kinds, of the items of each, and of the languages of each
    // item. After them comes where the data is, and then the data.
    let icons = count as u32;
    let kinds = 16 + 2 * 8;
    let groups = kinds + 16 + icons * 8;
    let languages = groups + 16 + 8;
    let places = languages + (icons + 1) * 24;
    let mut out = Vec::new();
    let directory = |out: &mut Vec<u8>, entries: &[(u32, u32)]| {
        out.extend([0; 14]);
        out.extend((entries.len() as u16).to_le_bytes());
        for (id, to) in entries {
            out.extend(id.to_le_bytes());
            out.extend(to.to_le_bytes());
        }
    };
    let language = |i: u32| languages + i * 24;
    directory(&mut out, &[(ICON, kinds | DEEPER), (ICON_GROUP, groups | DEEPER)]);
    let list: Vec<_> = (0..icons).map(|i| (i + 1, language(i) | DEEPER)).collect();
    directory(&mut out, &list);
    directory(&mut out, &[(1, language(icons) | DEEPER)]);
    for i in 0..=icons {
        directory(&mut out, &[(ENGLISH, places + i * 16)]);
    }
    let mut data = Vec::new();
    let start = places as usize + items.len() * 16;
    let mut fixes = Vec::new();
    for (_, _, bytes) in &items {
        // The linker turns this into where it is in memory.
        fixes.push(out.len() as u32);
        out.extend(((start + data.len()) as u32).to_le_bytes());
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend([0; 8]);
        data.extend(*bytes);
        data.resize(data.len().next_multiple_of(8), 0);
    }
    out.extend(data);

    const HEADERS: u32 = 20 + 40;
    let relocations = HEADERS + out.len() as u32;
    let symbols = relocations + fixes.len() as u32 * 10;
    let mut file = Vec::new();
    file.extend(0x8664_u16.to_le_bytes());
    file.extend(1_u16.to_le_bytes());
    file.extend([0; 4]);
    file.extend(symbols.to_le_bytes());
    file.extend(1_u32.to_le_bytes());
    file.extend([0; 4]);
    file.extend(b".rsrc\0\0\0");
    file.extend([0; 8]);
    file.extend((out.len() as u32).to_le_bytes());
    file.extend(HEADERS.to_le_bytes());
    file.extend(relocations.to_le_bytes());
    file.extend([0; 4]);
    file.extend((fixes.len() as u16).to_le_bytes());
    file.extend([0; 2]);
    // Readable data, on a multiple of 8.
    file.extend(0x4040_0040_u32.to_le_bytes());
    file.extend(out);
    for at in fixes {
        file.extend(at.to_le_bytes());
        file.extend(0_u32.to_le_bytes());
        // Relative to where the program is loaded.
        file.extend(3_u16.to_le_bytes());
    }
    // The section itself is the only symbol.
    file.extend(b".rsrc\0\0\0");
    file.extend(0_u32.to_le_bytes());
    file.extend(1_u16.to_le_bytes());
    file.extend(0_u16.to_le_bytes());
    file.extend([3, 0]);
    // No longer names.
    file.extend(4_u32.to_le_bytes());
    file
}
