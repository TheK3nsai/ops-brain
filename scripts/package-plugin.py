#!/usr/bin/env python3
"""Build a self-hosted Claude Code plugin folder and ZIP without reading credentials."""

import argparse
import json
from pathlib import Path
import shutil
import sys
from urllib.parse import urlsplit
import zipfile


REPO = Path(__file__).resolve().parents[1]
SOURCE = REPO / "plugins" / "ops-brain-bus"
TARGET = "claude"
NAME = "ops-brain-bus"


def read_file(root, relative):
    path = root / relative
    # Only ship the explicit files below, never a working tree or private config.
    if path.resolve() != path.absolute() or not path.is_file():
        raise ValueError(f"Package input must be a regular, non-symlink file: {relative}")
    return path.read_bytes()


def json_bytes(value):
    return (json.dumps(value, indent=2, ensure_ascii=False) + "\n").encode()


def package_files(url, source=SOURCE, repo=REPO, auth="token", oauth_client_id=None):
    if auth not in ("token", "oauth"):
        raise ValueError("Unknown plugin authentication mode")
    if oauth_client_id is not None:
        if auth != "oauth":
            raise ValueError("A provided OAuth client ID requires --auth oauth")
        if not oauth_client_id or len(oauth_client_id) > 2048 or any(
                character.isspace() or ord(character) < 32 for character in oauth_client_id):
            raise ValueError("Invalid OAuth client ID")
    try:
        parsed = urlsplit(url)
        hostname = parsed.hostname
        parsed.port  # Reject malformed ports without echoing the authority.
    except ValueError:
        raise ValueError("Invalid MCP URL") from None
    if (parsed.scheme not in ("http", "https") or not hostname
            or parsed.username or parsed.password or parsed.query or parsed.fragment
            or any(character.isspace() or ord(character) < 32 for character in url)
            or (parsed.scheme == "http" and hostname not in ("localhost", "127.0.0.1", "::1"))):
        raise ValueError("Use an HTTPS MCP URL without credentials, query, fragment or whitespace (HTTP is loopback-only)")
    metadata = json.loads(read_file(source, ".claude-plugin/plugin.json"))
    # Select only documented manifest fields rather than forwarding arbitrary keys.
    common = {key: metadata[key] for key in (
        "name", "version", "description", "author", "homepage", "repository", "license", "keywords"
    )}
    if common["name"] != NAME:
        raise ValueError("Unexpected plugin name")
    files = {path: read_file(source, path) for path in (
        "README.md", "assets/logo.svg", "skills/ops-brain-bus/SKILL.md"
    )}
    for license_name in ("LICENSE-MIT", "LICENSE-APACHE"):
        files[license_name] = read_file(repo, license_name)
    mcp = json.loads(read_file(source, "mcp.json"))
    # Keep placeholders literal. Building a distributable must never resolve the
    # builder's environment, particularly OPS_BRAIN_AGENT_TOKEN.
    server = mcp.get("mcpServers", {}).get("ops-brain")
    expected = {"type": "http", "url": "${OPS_BRAIN_URL}",
                "headers": {"Authorization": "Bearer ${OPS_BRAIN_AGENT_TOKEN}"}}
    if server != expected or set(mcp) != {"mcpServers"} or len(mcp["mcpServers"]) != 1:
        raise ValueError("MCP source must contain only the documented URL and token placeholders")
    # Pin the non-secret endpoint at build time; credentials always stay unresolved.
    server["url"] = url
    if auth == "oauth":
        if parsed.scheme != "https":
            raise ValueError("OAuth packages require an HTTPS resource URL")
        server.pop("headers")
        if oauth_client_id is not None:
            server["oauth"] = {"clientId": oauth_client_id}
    manifest = dict(
        common,
        skills="./skills/",
        mcpServers="./.mcp.json",
        privacyPolicyUrl=metadata["homepage"] + "#privacy-and-data-handling",
    )
    files[".claude-plugin/plugin.json"] = json_bytes(manifest)
    files[".mcp.json"] = json_bytes(mcp)
    return files


def build(output, url, source=SOURCE, repo=REPO, auth="token", oauth_client_id=None):
    output = Path(output)
    # Plan every input before creating output, including rejection of a credential
    # accidentally substituted into source MCP configuration.
    files = package_files(url, source, repo, auth, oauth_client_id)
    # A new directory makes accidental overwrites (including existing credentials)
    # impossible, and keeps archives out of the source plugin.
    if output.resolve() == source.resolve() or source.resolve() in output.resolve().parents:
        raise ValueError("Output must be outside the source plugin")
    output.mkdir(parents=True, exist_ok=False)
    try:
        root = output / TARGET / NAME
        for relative, data in sorted(files.items()):
            destination = root / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_bytes(data)
        catalog_path = output / TARGET / ".claude-plugin/marketplace.json"
        catalog = {
            "name": "ops-brain-local",
            "owner": json.loads(files[".claude-plugin/plugin.json"])["author"],
            "plugins": [{"name": NAME, "source": f"./{NAME}"}],
            "metadata": {"description": "Connect your agents to your self-hosted ops-brain handoff bus"},
        }
        catalog_path.parent.mkdir(parents=True, exist_ok=True)
        catalog_path.write_bytes(json_bytes(catalog))
        archive = output / f"{NAME}-{TARGET}.zip"
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as bundle:
            for relative, data in sorted(files.items()):
                entry = zipfile.ZipInfo(f"{NAME}/{relative}", date_time=(2020, 1, 1, 0, 0, 0))
                entry.compress_type = zipfile.ZIP_DEFLATED
                entry.external_attr = 0o100644 << 16
                bundle.writestr(entry, data)
    except BaseException:
        shutil.rmtree(output)
        raise
    return archive


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True, help="new directory for the folder and ZIP")
    parser.add_argument("--url", required=True, help="your non-secret MCP endpoint; embedded in the package")
    parser.add_argument("--auth", choices=("token", "oauth"), default="token",
                        help="fixed per-agent token (default), or external OAuth sign-in")
    parser.add_argument("--oauth-client-id", help="public, pre-registered PKCE client ID (requires --auth oauth; never a secret)")
    args = parser.parse_args()
    try:
        archive = build(args.output, args.url, auth=args.auth, oauth_client_id=args.oauth_client_id)
    except (OSError, ValueError, KeyError) as error:
        parser.exit(1, f"Plugin packaging failed: {error}\n")
    print(f"Built {archive}")
    print(f"Built for {args.auth} authentication; package validation does not establish public directory approval.")


if __name__ == "__main__":
    sys.exit(main())
