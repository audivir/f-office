#!/usr/bin/env python3
"""Single-source-of-truth desktop channel loader backed by `editor/packaging/channels.toml`."""

from __future__ import annotations

import os
import tomllib
from dataclasses import dataclass
from pathlib import Path

PACKAGING_DIR = Path(__file__).resolve().parent
CHANNELS_TOML = PACKAGING_DIR / "channels.toml"
VALID_CHANNELS = ("stable", "staging")


@dataclass(frozen=True)
class ChannelSpec:
    """All packaging and runtime metadata for one desktop release channel."""

    id: str
    app_name: str
    bundle_id: str
    macos_app_bundle: str
    macos_icon_stem: str
    macos_icons_dir: str
    macos_ls_handler_rank: str
    macos_dmg_prefix: str
    macos_executable: str
    macos_cli_executable: str
    linux_package: str
    linux_desktop_bin: str
    linux_cli_bin: str
    linux_desktop_id: str
    linux_apt_sources: str
    linux_apt_keyring: str
    linux_rpm_repo: str
    linux_rpm_gpg_key: str
    linux_apt_repo_url: str
    linux_rpm_repo_url: str
    linux_rpm_gpgkey_url: str
    windows_executable: str
    windows_cli_executable: str
    config_dir_macos: str
    config_dir_windows: str
    config_dir_unix: str
    socket_dir_macos: str
    socket_dir_unix: str
    socket_dir_temp_prefix: str
    update_manifest_url: str
    downloads_prefix: str
    repo_prefix: str


def normalize_channel(channel: str | None = None) -> str:
    """Validates and returns a canonical channel name (`stable` or `staging`)."""
    raw = os.environ.get("F_OFFICE_CHANNEL", "stable") if channel is None else channel
    cleaned = raw.strip().lower()
    if cleaned not in VALID_CHANNELS:
        raise ValueError(
            f"unsupported F-Office channel {raw!r}; expected one of {', '.join(VALID_CHANNELS)}"
        )
    return cleaned


def load_channel(channel: str | None = None, *, toml_path: Path = CHANNELS_TOML) -> ChannelSpec:
    """Loads one validated [`ChannelSpec`] from `channels.toml`."""
    name = normalize_channel(channel)
    data = tomllib.loads(toml_path.read_text("utf-8"))
    if name not in data or not isinstance(data[name], dict):
        raise ValueError(f"channel {name!r} missing from {toml_path}")
    return ChannelSpec(**data[name])
