#![no_std]
#![no_main]

use userland::{basename, copy_file, entry, is_dir, join_path, println};

/// `cp KAYNAK HEDEF`: dosya kopyalar. HEDEF bir dizinse dosya o dizine aynı adla konur.
fn main(args: &[&str]) -> i32 {
    if args.len() != 3 {
        println!("kullanim: cp KAYNAK HEDEF");
        return 2;
    }
    let (source, destination) = (args[1], args[2]);
    if is_dir(source) {
        println!("cp: {}: dizin (yalnizca dosyalar kopyalanir)", source);
        return 1;
    }
    let mut buffer = [0u8; 256];
    let target = if is_dir(destination) { join_path(destination, basename(source), &mut buffer) } else { destination };
    let result = copy_file(source, target);
    if result < 0 {
        println!("cp: {} -> {}: hata ({})", source, target, result);
        return 1;
    }
    0
}

entry!(main);
