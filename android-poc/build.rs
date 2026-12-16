use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../locales");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut langs: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_dir()).collect();
    langs.sort();
    let mut out = String::from("&[\n");
    for lang in langs {
        println!("cargo:rerun-if-changed={}", lang.display());
        let mut files: Vec<_> = std::fs::read_dir(&lang).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "ftl")).collect();
        files.sort();
        out += &format!("    ({:?}, &[\n", lang.file_name().unwrap().to_string_lossy());
        for path in files {
            println!("cargo:rerun-if-changed={}", path.display());
            out += &format!("        include_str!({:?}),\n", path.canonicalize().unwrap().display().to_string());
        }
        out += "    ]),\n";
    }
    out += "]\n";
    std::fs::write(PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("locales.rs"), out).unwrap();
}
