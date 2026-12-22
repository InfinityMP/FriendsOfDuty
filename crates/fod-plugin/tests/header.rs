//! `include/fod_plugin.h` is made from `src/abi.rs` and kept in step with it. After a change of the ABI:
//! `FOD_WRITE_HEADER=1 cargo test -p fod-plugin --test header`.

use std::path::Path;

fn made() -> String {
    use cbindgen::{Config, EnumConfig, ExportConfig, ItemType, Language, RenameRule, Style};
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    // What no function mentions is asked for by name.
    let alone = std::fs::read_to_string(root.join("src/abi.rs")).unwrap();
    let include = alone
        .lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("pub ")?;
            let rest = ["struct ", "enum ", "type "].iter().find_map(|k| rest.strip_prefix(k))?;
            Some(rest.split(|c: char| !c.is_alphanumeric()).next()?.to_string())
        })
        .collect();
    let config = Config {
        language: Language::C,
        style: Style::Both,
        cpp_compat: true,
        documentation: true,
        line_length: 120,
        tab_width: 4,
        header: Some("/* The plugin ABI of Friends of Duty (docs/MODS.md). Made from crates/fod-plugin/src/abi.rs. */".into()),
        include_guard: Some("FOD_PLUGIN_H".into()),
        after_includes: Some(
            "\n/* Before the plugin's own load function: `FOD_EXPORT int32_t fod_plugin_load(const FodApi *api, FodMod *me)`. */\n\
             #ifdef __cplusplus\n#define FOD_C extern \"C\"\n#else\n#define FOD_C\n#endif\n\
             #ifdef _WIN32\n#define FOD_EXPORT FOD_C __declspec(dllexport)\n#else\n\
             #define FOD_EXPORT FOD_C __attribute__((visibility(\"default\")))\n#endif"
                .into(),
        ),
        enumeration: EnumConfig {
            prefix_with_name: true,
            rename_variants: RenameRule::ScreamingSnakeCase,
            ..Default::default()
        },
        export: ExportConfig {
            prefix: Some("Fod".into()),
            // Numbers are named as C names them.
            rename: ["ABI", "NOBODY", "WORLD", "ROOM_CLOSED", "ROOM_FULL", "ROOM_HIDDEN"]
                .map(|n| (n.to_string(), format!("FOD_{n}")))
                .into(),
            renaming_overrides_prefixing: true,
            include,
            item_types: vec![
                ItemType::Constants,
                ItemType::Enums,
                ItemType::Structs,
                ItemType::Typedefs,
                ItemType::OpaqueItems,
            ],
            ..Default::default()
        },
        ..Default::default()
    };
    let mut out = Vec::new();
    cbindgen::Builder::new()
        .with_config(config)
        .with_src(root.join("src/abi.rs"))
        .generate()
        .expect("the ABI is plain enough for C")
        .write(&mut out);
    String::from_utf8(out).unwrap().replace("\r\n", "\n")
}

#[test]
fn the_header_is_the_abi() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("include").join("fod_plugin.h");
    let made = made();
    if std::env::var_os("FOD_WRITE_HEADER").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &made).unwrap();
    }
    let there = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert!(there == made, "{} is not what src/abi.rs says: write it again", path.display());
}
