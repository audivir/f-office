//! Verifies that `editor/src/theme.rs` light and dark palettes stay byte-for-byte in sync with
//! the canonical viewer design tokens in `packages/docs-react/src/tokens.css`.

use f_office_editor::theme::{DARK, LIGHT, Palette, Token};

const TOKENS_CSS: &str = include_str!("../../packages/docs-react/src/tokens.css");

fn parse_hex(hex: &str) -> u32 {
    let hex = hex.trim().trim_start_matches('#');
    assert_eq!(hex.len(), 6, "expected 6-digit hex color, got {hex:?}");
    u32::from_str_radix(hex, 16).expect("valid hex color")
}

fn parse_rgb_alpha(expr: &str) -> (u32, f32) {
    let inner = expr
        .trim()
        .strip_prefix("rgb(")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or_else(|| panic!("expected rgb(...) expression, got {expr:?}"));
    let (channels, alpha) = inner
        .split_once('/')
        .unwrap_or_else(|| panic!("expected rgb(r g b / a), got {expr:?}"));
    let parts: Vec<u32> = channels
        .split_whitespace()
        .map(|p| p.parse::<u32>().expect("rgb channel"))
        .collect();
    assert_eq!(parts.len(), 3, "expected 3 RGB channels in {expr:?}");
    let rgb = (parts[0] << 16) | (parts[1] << 8) | parts[2];
    let a = alpha.trim().parse::<f32>().expect("alpha");
    (rgb, a)
}

fn parse_color(expr: &str) -> (u32, f32) {
    let expr = expr.trim();
    if expr.starts_with('#') {
        (parse_hex(expr), 1.0)
    } else if expr.starts_with("rgb(") {
        parse_rgb_alpha(expr)
    } else {
        panic!("unsupported CSS color expression {expr:?}");
    }
}

fn find_css_var(name: &str) -> String {
    let needle = format!("{name}:");
    let start = TOKENS_CSS
        .find(&needle)
        .unwrap_or_else(|| panic!("missing CSS variable {name} in tokens.css"));
    let rest = &TOKENS_CSS[start + needle.len()..];
    let end = rest
        .find(';')
        .unwrap_or_else(|| panic!("unterminated CSS variable {name}"));
    rest[..end].trim().to_owned()
}

fn parse_light_dark(name: &str) -> ((u32, f32), (u32, f32)) {
    let raw = find_css_var(name);
    if let Some(inner) = raw
        .strip_prefix("light-dark(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let mut depth = 0usize;
        let mut split = None;
        for (idx, ch) in inner.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    split = Some(idx);
                    break;
                }
                _ => {}
            }
        }
        let idx = split.unwrap_or_else(|| panic!("expected comma in {raw:?}"));
        let light = parse_color(&inner[..idx]);
        let dark = parse_color(&inner[idx + 1..]);
        (light, dark)
    } else {
        let same = parse_color(&raw);
        (same, same)
    }
}

fn assert_token_eq(label: &str, token: Token, expected: (u32, f32)) {
    let actual = token.hsla();
    let expected_hsla = Token::translucent(expected.0, expected.1).hsla();
    assert!(
        (actual.h - expected_hsla.h).abs() < 1e-4
            && (actual.s - expected_hsla.s).abs() < 1e-4
            && (actual.l - expected_hsla.l).abs() < 1e-4
            && (actual.a - expected_hsla.a).abs() < 1e-4,
        "theme token {label} drifted from tokens.css: editor={actual:?} vs css={expected_hsla:?} (expected #{:06x} / {})",
        expected.0,
        expected.1,
    );
}

#[test]
fn editor_theme_palettes_match_docs_react_tokens_css() {
    type TokenField = (&'static str, fn(&Palette) -> Token);
    let pairs: &[TokenField] = &[
        ("--f-office-background", |p| p.background),
        ("--f-office-foreground", |p| p.foreground),
        ("--f-office-card", |p| p.card),
        ("--f-office-popover", |p| p.popover),
        ("--f-office-primary", |p| p.primary),
        ("--f-office-primary-foreground", |p| p.primary_foreground),
        ("--f-office-secondary", |p| p.secondary),
        ("--f-office-muted", |p| p.muted),
        ("--f-office-muted-foreground", |p| p.muted_foreground),
        ("--f-office-accent", |p| p.accent),
        ("--f-office-border", |p| p.border),
        ("--f-office-input", |p| p.input),
        ("--f-office-ring", |p| p.ring),
        ("--f-office-drop", |p| p.drop),
        ("--f-office-page-line", |p| p.page_line),
        ("--f-office-fidelity-degraded-fg", |p| p.destructive),
        ("--f-office-paper-edit", |p| p.paper_edit),
        ("--f-office-paper-match", |p| p.paper_match),
        ("--f-office-paper-match-current", |p| p.paper_match_current),
    ];

    for &(var_name, field) in pairs {
        let (light_expected, dark_expected) = parse_light_dark(var_name);
        assert_token_eq(&format!("LIGHT.{var_name}"), field(&LIGHT), light_expected);
        assert_token_eq(&format!("DARK.{var_name}"), field(&DARK), dark_expected);
    }

    // agent-soft (10% of primary) and agent-line (32% of primary).
    let (light_primary, dark_primary) = parse_light_dark("--f-office-primary");
    assert_token_eq(
        "LIGHT.agent_soft",
        LIGHT.agent_soft,
        (light_primary.0, 0.10),
    );
    assert_token_eq(
        "LIGHT.agent_line",
        LIGHT.agent_line,
        (light_primary.0, 0.32),
    );
    assert_token_eq("DARK.agent_soft", DARK.agent_soft, (dark_primary.0, 0.10));
    assert_token_eq("DARK.agent_line", DARK.agent_line, (dark_primary.0, 0.32));
}
