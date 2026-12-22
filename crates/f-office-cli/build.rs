//! Build script for `f-office-cli`: validates build-time release channel (`F_OFFICE_CHANNEL`,
//! defaulting to `stable`) and optional `F_OFFICE_BUILD_VERSION` override (defaulting to
//! `CARGO_PKG_VERSION`).

use std::env;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed=F_OFFICE_CHANNEL");
    println!("cargo:rerun-if-env-changed=F_OFFICE_BUILD_VERSION");

    let channel_raw = env::var("F_OFFICE_CHANNEL").unwrap_or_else(|_| "stable".to_owned());
    let channel = channel_raw.trim();
    if channel != "stable" && channel != "staging" {
        return Err(format!(
            "invalid F_OFFICE_CHANNEL={channel_raw:?}; expected \"stable\" or \"staging\""
        )
        .into());
    }
    println!("cargo:rustc-env=F_OFFICE_CHANNEL={channel}");

    let pkg_version = env::var("CARGO_PKG_VERSION")?;
    let app_version = match env::var("F_OFFICE_BUILD_VERSION") {
        Ok(raw_ver) if !raw_ver.trim().is_empty() => {
            let cleaned = raw_ver.trim().trim_start_matches('v').to_owned();
            if !cleaned.as_bytes().first().is_some_and(u8::is_ascii_digit)
                || !cleaned
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
            {
                return Err(format!("invalid F_OFFICE_BUILD_VERSION={raw_ver:?}").into());
            }
            cleaned
        }
        _ => pkg_version,
    };
    println!("cargo:rustc-env=F_OFFICE_BUILD_VERSION={app_version}");
    Ok(())
}
