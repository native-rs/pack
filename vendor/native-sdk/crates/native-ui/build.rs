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

    let path = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo OUT_DIR")).join("design.rs");
    fs::write(path, out).expect("write native. Design Rust tokens");
}

fn emit_theme(out: &mut String, const_name: &str, palette_key: &str, tokens: &Value) {
    writeln!(out, "pub const {const_name}: Theme = Theme {{").unwrap();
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
