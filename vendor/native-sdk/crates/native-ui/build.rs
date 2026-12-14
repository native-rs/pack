use serde_json::{Map, Value};
use std::{fmt::Write as _, fs, path::PathBuf};

const TOKENS: &str = "tokens/native-ui.v2.json";

fn main() {
    println!("cargo:rerun-if-changed={TOKENS}");
    let tokens: Value =
        serde_json::from_slice(&fs::read(TOKENS).expect("read native. Design tokens"))
            .expect("valid native. Design JSON");
    assert_eq!(tokens["schema_version"], 2, "unsupported Design schema");
    let mut out = String::new();
    writeln!(
        out,
        "pub const DESIGN_REVISION: &str = {:?};",
        tokens["revision"].as_str().expect("Design revision")
    )
    .unwrap();

    writeln!(
        out,
        "pub const DESIGN_RELEASE: &str = {:?};",
        tokens["release"].as_str().expect("Design release")
    )
    .unwrap();
    emit_profile(&mut out, &tokens);

    emit_theme(&mut out, "LIGHT", "light", &tokens);
    emit_theme(&mut out, "DARK", "dark", &tokens);

    let backdrop = section(&tokens, "backdrop");
    out.push_str("pub const BACKDROP: BackdropSpec = BackdropSpec {\n");
    writeln!(
        out,
        "default: {:?},",
        backdrop["default"].as_str().expect("backdrop default")
    )
    .unwrap();
    color_field(&mut out, "light_tint", &backdrop["light_tint"]);
    float_field(&mut out, "light_opacity", &backdrop["light_opacity"]);
    color_field(&mut out, "dark_tint", &backdrop["dark_tint"]);
    float_field(&mut out, "dark_opacity", &backdrop["dark_opacity"]);
    float_field(
        &mut out,
        "popup_light_opacity",
        &backdrop["popup_light_opacity"],
    );
    float_field(
        &mut out,
        "popup_dark_opacity",
        &backdrop["popup_dark_opacity"],
    );
    out.push_str("};\n");

    let dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    fs::write(dir.join("design.rs"), out).expect("write native. Design Rust tokens");
    fs::write(dir.join("icons.rs"), icons()).expect("write native. Design icons");
}

/// The parts of the look a person may choose: accents, the compact density, window materials.
fn emit_profile(out: &mut String, tokens: &Value) {
    let accents = section(tokens, "accents");
    let names: Vec<&String> = accents.keys().collect();
    assert_eq!(
        names,
        ["graphite", "green", "orange", "rose"],
        "Accent lists exactly the accents of this Design release"
    );
    for scheme in ["light", "dark"] {
        writeln!(
            out,
            "pub(crate) const ACCENTS_{}: [AccentColors; {}] = [",
            scheme.to_uppercase(),
            names.len()
        )
        .unwrap();
        for name in &names {
            out.push_str("AccentColors {\n");
            colors(out, accents[*name][scheme].as_object().expect("accent"));
            out.push_str("},\n");
        }
        out.push_str("];\n");
    }
    let density = section(tokens, "density");
    assert_eq!(density["default"], "comfortable");
    out.push_str("pub(crate) const fn compact(mut m: Metrics) -> Metrics {\n");
    for (target, source) in density["compact"].as_object().expect("compact density") {
        let source = source.as_str().expect("compact metric name");
        writeln!(out, "m.{} = m.{};", field(target), field(source)).unwrap();
    }
    out.push_str("m\n}\n");
    let materials: Vec<&str> = section(tokens, "backdrop")["materials"]
        .as_array()
        .expect("materials")
        .iter()
        .map(|m| m.as_str().expect("material name"))
        .collect();
    assert_eq!(
        materials,
        ["mica_alt", "mica", "solid"],
        "Material lists exactly the materials of this Design release"
    );
}

/// One `Icon` variant per SVG of the Design release, plus the four window buttons.
fn icons() -> String {
    println!("cargo:rerun-if-changed=icons");
    let mut files: Vec<String> = fs::read_dir("icons")
        .expect("read Design icons")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(".svg").map(str::to_owned))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "Design icons are missing");
    let variant = |file: &str| -> String {
        file.split('_')
            .map(|word| {
                let mut chars = word.chars();
                let first = chars.next().expect("icon file name").to_ascii_uppercase();
                format!("{first}{}", chars.as_str())
            })
            .collect()
    };
    const WINDOW: [&str; 4] = [
        "WindowMinimize",
        "WindowMaximize",
        "WindowRestore",
        "WindowClose",
    ];
    let mut out = String::from(
        "/// An icon of the Design release.\n#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]\npub enum Icon {\n",
    );
    for file in &files {
        writeln!(out, "{},", variant(file)).unwrap();
    }
    for name in WINDOW {
        writeln!(out, "{name},").unwrap();
    }
    out.push_str(
        "}\nimpl Icon {\n/// Every icon, command icons first.\npub const ALL: &[Self] = &[\n",
    );
    for file in &files {
        writeln!(out, "Self::{},", variant(file)).unwrap();
    }
    for name in WINDOW {
        writeln!(out, "Self::{name},").unwrap();
    }
    out.push_str(
        "];\n/// The icon as SVG, 16 × 16 or 20 × 20, painted in one colour. `None` for the window buttons.\npub const fn svg(self) -> Option<&'static [u8]> {\nmatch self {\n",
    );
    let root = std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir");
    for file in &files {
        writeln!(
            out,
            "Self::{} => Some(include_bytes!({:?})),",
            variant(file),
            format!("{root}/icons/{file}.svg")
        )
        .unwrap();
    }
    out.push_str("_ => None,\n}\n}\n/// The file name in `native-rs/design`, without `.svg`.\npub const fn name(self) -> &'static str {\nmatch self {\n");
    for file in &files {
        writeln!(out, "Self::{} => {file:?},", variant(file)).unwrap();
    }
    out.push_str("Self::WindowMinimize => \"window_minimize\",\nSelf::WindowMaximize => \"window_maximize\",\nSelf::WindowRestore => \"window_restore\",\nSelf::WindowClose => \"window_close\",\n}\n}\n}\n");
    out
}

fn emit_theme(out: &mut String, const_name: &str, palette_key: &str, tokens: &Value) {
    writeln!(out, "pub const {const_name}: Theme = Theme {{").unwrap();
    writeln!(
        out,
        "scheme: ColorScheme::{},",
        if palette_key == "light" {
            "Light"
        } else {
            "Dark"
        }
    )
    .unwrap();
    out.push_str("density: Density::Comfortable,\nmaterial: Material::MicaAlt,\n");
    out.push_str("colors: Palette {\n");
    colors(out, section(tokens, palette_key));
    out.push_str("},\nmetrics: Metrics {\n");
    numbers(out, section(tokens, "metrics"));
    out.push_str("},\ntypography: Typography {\n");
    for (role, value) in section(tokens, "type") {
        if let Some(text) = value.as_str() {
            writeln!(out, "{}: {text:?},", field(role)).unwrap();
        } else {
            number(out, role, value);
        }
    }
    out.push_str("},\nmotion: Motion {\n");
    numbers(out, section(tokens, "motion"));
    let wash = section(tokens, "wash");
    out.push_str("},\nwash: Wash {\n");
    color_field(out, "tint", &wash[&format!("{palette_key}_tint")]);
    float_field(
        out,
        "hover_opacity",
        &wash[&format!("{palette_key}_hover_opacity")],
    );
    float_field(out, "disabled_opacity", &wash["disabled_opacity"]);
    out.push_str("},\n};\n");
}

fn colors(out: &mut String, properties: &Map<String, Value>) {
    for (role, value) in properties {
        color_field(out, role, value);
    }
}

fn color_field(out: &mut String, role: &str, value: &Value) {
    let hex = value
        .as_str()
        .and_then(|v| v.strip_prefix('#'))
        .filter(|v| v.len() == 6)
        .expect("palette values are RGB hex");
    let color = u32::from_str_radix(hex, 16).expect("valid RGB hex");
    writeln!(out, "{}: Rgb::from_hex(0x{color:06x}),", field(role)).unwrap();
}

fn float_field(out: &mut String, role: &str, value: &Value) {
    let num = value.as_f64().expect("valid float token");
    writeln!(out, "{}: {num:?}f32,", field(role)).unwrap();
}

fn section<'a>(tokens: &'a Value, name: &str) -> &'a Map<String, Value> {
    tokens[name]
        .as_object()
        .unwrap_or_else(|| panic!("missing Design section {name}"))
}

fn field(role: &str) -> &str {
    assert!(!role.is_empty() && role.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
    role
}

fn numbers(out: &mut String, properties: &Map<String, Value>) {
    for (role, value) in properties {
        number(out, role, value);
    }
}

fn number(out: &mut String, role: &str, value: &Value) {
    let value = value
        .as_u64()
        .and_then(|v| u16::try_from(v).ok())
        .expect("valid Design distance");
    writeln!(out, "{}: {value},", field(role)).unwrap();
}
