//! Build script for `f-office-editor`:
//! 1. Generates compile-time [`MessageKey`] enum, English fallback table, and key-string lookup
//!    directly from `../locales/en.json` (zero non-English strings compiled into the binary/WASM).
//! 2. Validates the build-time release channel (`F_OFFICE_CHANNEL`, defaulting to `stable`) and
//!    optional `F_OFFICE_BUILD_VERSION` override, reads canonical channel metadata directly from
//!    `packaging/channels.toml`, and emits `$OUT_DIR/channel_meta.rs`.

#[path = "src/flat_json.rs"]
mod flat_json;

use std::collections::BTreeMap;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let out_dir = PathBuf::from(env::var("OUT_DIR")?);

    // 1. Locale message keys.
    let en_path = manifest_dir.join("../locales/en.json");
    println!("cargo:rerun-if-changed={}", en_path.display());

    let raw = fs::read_to_string(&en_path)
        .map_err(|err| format!("failed to read {}: {err}", en_path.display()))?;
    let mut entries = flat_json::parse_flat_json_object(&raw)
        .map_err(|err| format!("invalid locale catalog {}: {err}", en_path.display()))?;
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let out_path = out_dir.join("messages.rs");
    let generated = emit_messages_rs(&entries)?;
    fs::write(&out_path, generated)
        .map_err(|err| format!("failed to write {}: {err}", out_path.display()))?;

    // 2. Build-time release channel metadata from `packaging/channels.toml`.
    println!("cargo:rerun-if-env-changed=F_OFFICE_CHANNEL");
    println!("cargo:rerun-if-env-changed=F_OFFICE_BUILD_VERSION");
    let channels_path = manifest_dir.join("packaging/channels.toml");
    println!("cargo:rerun-if-changed={}", channels_path.display());

    let channel_raw = env::var("F_OFFICE_CHANNEL").unwrap_or_else(|_| "stable".to_owned());
    let channel = channel_raw.trim();

    let pkg_version = env::var("CARGO_PKG_VERSION")?;
    let app_version = match env::var("F_OFFICE_BUILD_VERSION") {
        Ok(raw_ver) if !raw_ver.trim().is_empty() => {
            let cleaned = raw_ver.trim().trim_start_matches('v').to_owned();
            validate_build_version(&cleaned)?;
            cleaned
        }
        _ => pkg_version,
    };

    let channels_toml = fs::read_to_string(&channels_path)
        .map_err(|err| format!("failed to read {}: {err}", channels_path.display()))?;
    let sections = parse_channel_sections(&channels_toml)?;
    if !sections.contains_key(channel) {
        let valid: Vec<&str> = sections.keys().map(String::as_str).collect();
        return Err(format!(
            "invalid F_OFFICE_CHANNEL={channel_raw:?}; expected one of {}",
            valid.join(", ")
        )
        .into());
    }
    let channel_rs = emit_channel_meta_rs(channel, &app_version, &sections)?;
    let channel_out = out_dir.join("channel_meta.rs");
    fs::write(&channel_out, channel_rs)
        .map_err(|err| format!("failed to write {}: {err}", channel_out.display()))?;

    // 3. Bundle release notes from `CHANGELOG.md`.
    let changelog_src = manifest_dir.join("../CHANGELOG.md");
    println!("cargo:rerun-if-changed={}", changelog_src.display());
    let changelog_text = fs::read_to_string(&changelog_src)
        .map_err(|err| format!("failed to read {}: {err}", changelog_src.display()))?;
    let changelog_out = out_dir.join("bundled_changelog.md");
    fs::write(&changelog_out, changelog_text)
        .map_err(|err| format!("failed to write {}: {err}", changelog_out.display()))?;

    Ok(())
}

fn validate_build_version(version: &str) -> Result<(), String> {
    if !version.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return Err(format!(
            "invalid F_OFFICE_BUILD_VERSION={version:?}: must start with an ASCII digit"
        ));
    }
    if !version
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
    {
        return Err(format!(
            "invalid F_OFFICE_BUILD_VERSION={version:?}: contains unsupported characters"
        ));
    }
    Ok(())
}

fn parse_channel_sections(src: &str) -> Result<BTreeMap<String, BTreeMap<String, String>>, String> {
    let mut sections: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for (idx, raw_line) in src.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let name = rest.trim().to_owned();
            if name.is_empty() {
                return Err(format!("channels.toml:{}: empty section header", idx + 1));
            }
            sections.entry(name.clone()).or_default();
            current = Some(name);
            continue;
        }
        let Some(section_name) = current.as_deref() else {
            return Err(format!(
                "channels.toml:{}: key outside section: {line}",
                idx + 1
            ));
        };
        let Some((k, v)) = line.split_once('=') else {
            return Err(format!("channels.toml:{}: expected key = value", idx + 1));
        };
        let key = k.trim().to_owned();
        let val = v.trim();
        let unquoted = val
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .ok_or_else(|| {
                format!(
                    "channels.toml:{}: expected double-quoted string for {key:?}",
                    idx + 1
                )
            })?;
        if let Some(map) = sections.get_mut(section_name) {
            map.insert(key, unquoted.to_owned());
        }
    }
    Ok(sections)
}

fn emit_channel_meta_rs(
    current_channel: &str,
    app_version: &str,
    sections: &BTreeMap<String, BTreeMap<String, String>>,
) -> Result<String, String> {
    const FIELDS: &[&str] = &[
        "id",
        "app_name",
        "bundle_id",
        "macos_app_bundle",
        "macos_icon_stem",
        "macos_ls_handler_rank",
        "macos_executable",
        "macos_cli_executable",
        "linux_package",
        "linux_desktop_bin",
        "linux_cli_bin",
        "linux_desktop_id",
        "linux_apt_sources",
        "linux_rpm_repo",
        "windows_executable",
        "windows_cli_executable",
        "config_dir_macos",
        "config_dir_windows",
        "config_dir_unix",
        "socket_dir_macos",
        "socket_dir_unix",
        "socket_dir_temp_prefix",
        "update_manifest_url",
    ];

    let mut out = String::new();
    out.push_str("// @generated by editor/build.rs from packaging/channels.toml. Do not edit.\n\n");
    let variant = if current_channel == "preview" {
        "Channel::Preview"
    } else {
        "Channel::Stable"
    };
    let _ = writeln!(
        out,
        "pub(crate) const CURRENT_CHANNEL: Channel = {variant};"
    );
    let _ = writeln!(out, "pub const APP_VERSION: &str = {app_version:?};\n");

    for (const_name, section_name) in [("STABLE_META", "stable"), ("PREVIEW_META", "preview")] {
        let map = sections
            .get(section_name)
            .ok_or_else(|| format!("packaging/channels.toml missing [{section_name}]"))?;
        let _ = writeln!(
            out,
            "pub(crate) const {const_name}: ChannelMeta = ChannelMeta {{"
        );
        for field in FIELDS {
            let val = map.get(*field).ok_or_else(|| {
                format!("packaging/channels.toml [{section_name}] missing key {field:?}")
            })?;
            let _ = writeln!(out, "    {field}: {val:?},");
        }
        out.push_str("};\n\n");
    }
    Ok(out)
}

fn emit_messages_rs(entries: &[(String, String)]) -> Result<String, String> {
    let mut out = String::with_capacity(entries.len() * 96);
    out.push_str("// @generated by editor/build.rs from ../locales/en.json. Do not edit.\n\n");
    out.push_str("/// Compile-time key for every shared UI message in `locales/en.json`.\n");
    out.push_str("#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]\n");
    out.push_str("#[repr(u16)]\n");
    out.push_str("pub enum MessageKey {\n");
    let mut variants = Vec::with_capacity(entries.len());
    for (k, v) in entries {
        variants.push((to_pascal_case(k)?, k.as_str(), v.as_str()));
    }
    for (idx, (variant, key, _)) in variants.iter().enumerate() {
        let _ = writeln!(out, "    /// `{key}`");
        let _ = writeln!(out, "    {variant} = {idx},");
    }
    out.push_str("}\n\n");

    let count = variants.len();
    out.push_str("impl MessageKey {\n");
    let _ = writeln!(
        out,
        "    /// Total number of message keys in `locales/en.json`."
    );
    let _ = writeln!(out, "    pub const COUNT: usize = {count};\n");

    out.push_str("    /// Returns the JSON key string for this message.\n");
    out.push_str("    #[must_use]\n");
    out.push_str("    #[expect(\n");
    out.push_str("        clippy::indexing_slicing,\n");
    out.push_str("        reason = \"repr(u16) discriminants are contiguous 0..COUNT\"\n");
    out.push_str("    )]\n");
    out.push_str("    pub const fn as_str(self) -> &'static str {\n");
    out.push_str("        KEY_NAMES[self as usize]\n");
    out.push_str("    }\n\n");

    out.push_str("    /// Returns the compiled-in English fallback string for this message.\n");
    out.push_str("    #[must_use]\n");
    out.push_str("    #[expect(\n");
    out.push_str("        clippy::indexing_slicing,\n");
    out.push_str("        reason = \"repr(u16) discriminants are contiguous 0..COUNT\"\n");
    out.push_str("    )]\n");
    out.push_str("    pub const fn english(self) -> &'static str {\n");
    out.push_str("        ENGLISH_STRINGS[self as usize]\n");
    out.push_str("    }\n\n");

    out.push_str("    /// Looks up a [`MessageKey`] by its JSON key name in O(log N) time.\n");
    out.push_str("    #[must_use]\n");
    out.push_str("    pub fn from_key(key: &str) -> Option<MessageKey> {\n");
    out.push_str("        KEY_LOOKUP\n");
    out.push_str("            .binary_search_by_key(&key, |(k, _)| *k)\n");
    out.push_str("            .ok()\n");
    out.push_str("            .and_then(|idx| KEY_LOOKUP.get(idx).map(|(_, variant)| *variant))\n");
    out.push_str("    }\n");
    out.push_str("}\n\n");

    let _ = writeln!(out, "const KEY_NAMES: [&str; {count}] = [");
    for (_, key, _) in &variants {
        let _ = writeln!(out, "    {key:?},");
    }
    out.push_str("];\n\n");

    let _ = writeln!(out, "const ENGLISH_STRINGS: [&str; {count}] = [");
    for (_, _, value) in &variants {
        let _ = writeln!(out, "    {value:?},");
    }
    out.push_str("];\n\n");

    let _ = writeln!(out, "const KEY_LOOKUP: [(&str, MessageKey); {count}] = [");
    for (variant, key, _) in &variants {
        let _ = writeln!(out, "    ({key:?}, MessageKey::{variant}),");
    }
    out.push_str("];\n");
    Ok(out)
}

fn to_pascal_case(key: &str) -> Result<String, String> {
    let mut out = String::with_capacity(key.len());
    for part in key.split(['.', '_', '-']) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            for ch in first.to_uppercase() {
                out.push(ch);
            }
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        return Err(format!("empty PascalCase identifier for key {key:?}"));
    }
    Ok(out)
}
