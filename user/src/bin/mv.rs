#![no_std]
#![no_main]

use userland::{EXDEV, basename, copy_file, entry, is_dir, join_path, println, rename, unlink};

/// `mv KAYNAK HEDEF`: yeniden adlandırır/taşır. HEDEF bir dizinse dosya o dizine konur. Farklı dosya sistemleri
/// arasında (`rename` EXDEV verir) dosyayı kopyalayıp kaynağı siler; dizinler bu şekilde taşınamaz.
fn main(args: &[&str]) -> i32 {
    if args.len() != 3 {
        println!("kullanim: mv KAYNAK HEDEF");
        return 2;
    }
    let (source, destination) = (args[1], args[2]);
    let mut buffer = [0u8; 256];
    let target = if is_dir(destination) { join_path(destination, basename(source), &mut buffer) } else { destination };
    let mut result = rename(source, target);
    if result == EXDEV {
        if is_dir(source) {
            println!("mv: {}: dizinler dosya sistemleri arasinda tasinamaz", source);
            return 1;
        }
        result = copy_file(source, target);
        if result >= 0 {
            result = unlink(source);
        }
    }
    if result < 0 {
        println!("mv: {} -> {}: hata ({})", source, target, result);
        return 1;
    }
    0
}

entry!(main);
