#!/usr/bin/env python3
"""Checks of the draft GitHub Release that the release workflow builds into.

The release workflow uploads every asset to a draft release and publishes nothing until every
build and smoke test has passed, so that a failed job can run again on the same version. These
commands read the release through `gh api` (with `GH_TOKEN` set):

  find --repo OWNER/NAME --tag vX.Y.Z
      Print the lines `release_id=ID` and `commit=SHA` for `GITHUB_OUTPUT`. Fails unless
      exactly one release carries the tag, that release is a draft, and it targets a full
      commit SHA.
  state --repo OWNER/NAME --release-id ID
      Print `draft` or `published`.
  check-assets --repo OWNER/NAME --release-id ID FOLDER...
      Fails unless the release is a draft whose assets are exactly the files of the folders,
      each asset with the bytes of its file.
  verify-published --repo OWNER/NAME --release-id ID --tag vX.Y.Z --commit SHA
      Fails unless the release is published under the tag, the tag points to the commit, and
      the release is the repository's latest.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

COMMIT_SHA = re.compile(r"[0-9a-f]{40}")
CHUNK_BYTES = 1 << 20


class DraftError(Exception):
    """The release is not in the state that the release workflow needs."""


def parse_pages(text: str) -> list[dict]:
    """The items of the JSON arrays that `gh api --paginate` prints one after another."""
    decoder = json.JSONDecoder()
    items: list[dict] = []
    index = 0
    while True:
        while index < len(text) and text[index].isspace():
            index += 1
        if index == len(text):
            return items
        page, index = decoder.raw_decode(text, index)
        if not isinstance(page, list):
            raise DraftError("gh api --paginate printed a page that is not a JSON array")
        items.extend(page)


def pick_release(releases: list[dict], tag: str) -> tuple[int, str]:
    """The ID and the target commit of the one draft release that carries `tag`."""
    matching = [release for release in releases if release.get("tag_name") == tag]
    if len(matching) != 1:
        raise DraftError(
            f"expected exactly one release with the tag {tag}, found {len(matching)}; "
            f"create it with: gh release create {tag} --draft --target <commit SHA>"
        )
    release = matching[0]
    if release.get("draft") is not True:
        raise DraftError(
            f"the release {tag} is already published; the workflow builds only into a draft"
        )
    commit = str(release.get("target_commitish", ""))
    if not COMMIT_SHA.fullmatch(commit):
        raise DraftError(
            f"the draft release {tag} targets {commit!r}; give it a full 40-character "
            "commit SHA with: gh release edit <tag> --target <commit SHA>"
        )
    return int(release["id"]), commit


def release_state(release: dict) -> str:
    """`draft` or `published`."""
    return "draft" if release.get("draft") is True else "published"


def asset_problems(
    assets: list[dict], local: dict[str, str], remote_digests: dict[str, str]
) -> list[str]:
    """What keeps the release's assets from being exactly the local files.

    `local` maps each local file name to its SHA-256, and `remote_digests` maps each asset name
    to the SHA-256 of its downloaded bytes.
    """
    problems: list[str] = []
    names = [str(asset.get("name")) for asset in assets]
    for name in sorted({name for name in names if names.count(name) > 1}):
        problems.append(f"the asset {name} is on the release more than once")
    remote = {str(asset.get("name")): asset for asset in assets}
    for name in sorted(set(local) - set(remote)):
        problems.append(f"the asset {name} is missing")
    for name in sorted(set(remote) - set(local)):
        problems.append(f"the asset {name} was not built by this run; delete it from the draft")
    for name in sorted(set(local) & set(remote)):
        state = remote[name].get("state")
        if state != "uploaded":
            problems.append(f"the asset {name} is {state}, not uploaded")
        elif remote_digests.get(name) != local[name]:
            problems.append(
                f"the asset {name} has the SHA-256 {remote_digests.get(name)}, "
                f"the built file has {local[name]}"
            )
    return problems


def file_digest(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(CHUNK_BYTES):
            digest.update(chunk)
    return digest.hexdigest()


def local_digests(folders: list[Path]) -> dict[str, str]:
    """The SHA-256 of each file of the folders, by file name."""
    digests: dict[str, str] = {}
    for folder in folders:
        if not folder.is_dir():
            raise DraftError(f"{folder} is not a folder")
        for path in sorted(folder.iterdir()):
            if not path.is_file():
                raise DraftError(f"{path} is not a file; an asset folder holds files only")
            if path.name in digests:
                raise DraftError(f"two asset folders hold a file named {path.name}")
            digests[path.name] = file_digest(path)
    if not digests:
        raise DraftError("the asset folders hold no file")
    return digests


def gh_json(path: str) -> dict:
    """The JSON object that `gh api` reads at `path`; gh prints its own errors."""
    command = ["gh", "api", "-H", "Accept: application/vnd.github+json", path]
    output = subprocess.run(command, check=True, stdout=subprocess.PIPE, text=True).stdout
    value = json.loads(output)
    if not isinstance(value, dict):
        raise DraftError(f"gh api {path} did not print a JSON object")
    return value


def gh_pages(path: str) -> list[dict]:
    """The items of every page that `gh api --paginate` reads at `path`."""
    command = ["gh", "api", "-H", "Accept: application/vnd.github+json", "--paginate", path]
    output = subprocess.run(command, check=True, stdout=subprocess.PIPE, text=True).stdout
    return parse_pages(output)


def downloaded_digest(repo: str, asset_id: int) -> str:
    """The SHA-256 of the bytes that the API serves for the asset; drafts serve them too."""
    command = [
        "gh",
        "api",
        "-H",
        "Accept: application/octet-stream",
        f"repos/{repo}/releases/assets/{asset_id}",
    ]
    digest = hashlib.sha256()
    with subprocess.Popen(command, stdout=subprocess.PIPE) as process:
        if process.stdout is None:
            raise DraftError(f"could not read the download of the asset {asset_id}")
        while chunk := process.stdout.read(CHUNK_BYTES):
            digest.update(chunk)
    if process.returncode != 0:
        raise DraftError(f"could not download the asset {asset_id}")
    return digest.hexdigest()


def read_release(repo: str, release_id: int) -> dict:
    return gh_json(f"repos/{repo}/releases/{release_id}")


def find(args: argparse.Namespace) -> None:
    releases = gh_pages(f"repos/{args.repo}/releases?per_page=100")
    release_id, commit = pick_release(releases, args.tag)
    print(f"release_id={release_id}")
    print(f"commit={commit}")


def state(args: argparse.Namespace) -> None:
    print(release_state(read_release(args.repo, args.release_id)))


def check_assets(args: argparse.Namespace) -> None:
    if release_state(read_release(args.repo, args.release_id)) != "draft":
        raise DraftError(f"the release {args.release_id} is no longer a draft")
    local = local_digests([Path(folder) for folder in args.folders])
    assets = gh_pages(f"repos/{args.repo}/releases/{args.release_id}/assets?per_page=100")
    remote_digests = {
        str(asset["name"]): downloaded_digest(args.repo, int(asset["id"]))
        for asset in assets
        if asset.get("name") in local and asset.get("state") == "uploaded"
    }
    problems = asset_problems(assets, local, remote_digests)
    if problems:
        listed = "\n  ".join(problems)
        raise DraftError(f"the draft release does not hold the built assets:\n  {listed}")
    print(f"The draft release holds exactly the {len(local)} built assets.")


def verify_published(args: argparse.Namespace) -> None:
    published = read_release(args.repo, args.release_id)
    if release_state(published) != "published" or published.get("tag_name") != args.tag:
        raise DraftError(f"the release {args.release_id} is not published under {args.tag}")
    tagged = gh_json(f"repos/{args.repo}/commits/{args.tag}")
    if tagged.get("sha") != args.commit:
        raise DraftError(f"the tag {args.tag} points to {tagged.get('sha')}, not to {args.commit}")
    latest = gh_json(f"repos/{args.repo}/releases/latest")
    if latest.get("id") != args.release_id:
        raise DraftError(f"the release {args.tag} is published but is not the latest release")
    print(f"Published {args.tag} at {args.commit} as the latest release.")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    commands = parser.add_subparsers(dest="command", required=True)

    find_parser = commands.add_parser("find")
    find_parser.add_argument("--repo", required=True)
    find_parser.add_argument("--tag", required=True)
    find_parser.set_defaults(run=find)

    state_parser = commands.add_parser("state")
    state_parser.add_argument("--repo", required=True)
    state_parser.add_argument("--release-id", required=True, type=int)
    state_parser.set_defaults(run=state)

    check_parser = commands.add_parser("check-assets")
    check_parser.add_argument("--repo", required=True)
    check_parser.add_argument("--release-id", required=True, type=int)
    check_parser.add_argument("folders", nargs="+")
    check_parser.set_defaults(run=check_assets)

    verify_parser = commands.add_parser("verify-published")
    verify_parser.add_argument("--repo", required=True)
    verify_parser.add_argument("--release-id", required=True, type=int)
    verify_parser.add_argument("--tag", required=True)
    verify_parser.add_argument("--commit", required=True)
    verify_parser.set_defaults(run=verify_published)

    args = parser.parse_args(argv)
    try:
        args.run(args)
    except DraftError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
