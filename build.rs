use std::{env, fs, io::ErrorKind, path::PathBuf};

fn main() {
    // Optional artwork can land independently of the renderer. Embed it when
    // available, rather than depending on the launch directory at runtime.
    println!("cargo:rerun-if-changed=assets");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    for name in ["mark", "layers", "devices", "sim", "refresh", "handset"] {
        let file = format!("{name}.svg");
        let bytes = match fs::read(format!("assets/studio/{file}")) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("read studio artwork {file}: {error}"),
        };
        fs::write(out.join(file), bytes).expect("write bundled studio artwork");
    }
}
