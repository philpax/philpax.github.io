#!/usr/bin/env python3
"""
Generate a Markdown document listing all PRs authored by philpax
from specified GitHub organizations/users.
"""

import json
import subprocess
import sys
from collections import defaultdict
from datetime import date, datetime

AUTHOR = "philpax"
OWNERS = ["philpax", "jc2mp", "ferrobrew", "genresinspace"]
SINCE_DATE = "2025-11-01"
CACHE_FILE = "PR.json"
OUTPUT_FILE = "PR.md"


def gh(*args: str):
    """Run a GitHub CLI command that prints JSON. An error from it ends the script."""
    result = subprocess.run(["gh", *args], stdout=subprocess.PIPE, text=True, check=True)
    return json.loads(result.stdout)


def fetch_prs(owner: str) -> list[dict]:
    """Fetch closed and merged PRs by AUTHOR in the owner's public repositories."""
    return gh(
        "search", "prs",
        f"--author={AUTHOR}",
        f"--owner={owner}",
        f"--created=>={SINCE_DATE}",
        "--state=closed",
        "--visibility=public",
        "--limit=1000",
        "--json=title,url,createdAt,closedAt,state,repository",
    )


def parse_date(date_str: str) -> date:
    """The day of an ISO date and time."""
    return datetime.fromisoformat(date_str.replace("Z", "+00:00")).date()


def pr_meta(pr: dict) -> str:
    """The tag that shows a PR's dates and diff stats (see paxsite-content/src/md/component.rs)."""
    created, ended = parse_date(pr["createdAt"]), parse_date(pr["closedAt"])
    dates = f'date="{created}"' if ended == created else f'start="{created}" end="{ended}"'
    # A merged PR has a state of its own.
    closed = " closed" if pr["state"].upper() == "CLOSED" else ""
    return f'<PrMeta {dates} add={pr["additions"]} sub={pr["deletions"]}{closed} />'


def fetch_all_pr_data(cached_data: dict[str, list[dict]] | None = None) -> dict[str, list[dict]]:
    """Fetch all PR data from GitHub and return grouped by repo.

    Uses cached_data to avoid re-fetching diff stats for known PRs.
    """
    cached_prs: dict[str, dict] = {}
    if cached_data:
        for prs in cached_data.values():
            for pr in prs:
                cached_prs[pr["url"]] = pr

    # Oldest first
    all_prs = [pr for owner in OWNERS for pr in fetch_prs(owner)]
    all_prs.sort(key=lambda pr: pr["createdAt"])

    new = [pr for pr in all_prs if pr["url"] not in cached_prs]
    if new:
        print(f"Fetching diff stats for {len(new)} new PRs...", file=sys.stderr)
        for i, pr in enumerate(new, 1):
            print(f"\r  {i}/{len(new)}", end="", file=sys.stderr)
            cached_prs[pr["url"]] = gh("pr", "view", pr["url"], "--json=additions,deletions")
        print(file=sys.stderr)

    repos: dict[str, list[dict]] = defaultdict(list)
    for pr in all_prs:
        stats = cached_prs[pr["url"]]
        pr["additions"], pr["deletions"] = stats["additions"], stats["deletions"]
        repos[pr["repository"]["nameWithOwner"]].append(pr)
    return repos


def load_cached_data() -> dict[str, list[dict]] | None:
    """Load PR data from cache file if it exists."""
    try:
        with open(CACHE_FILE) as f:
            return json.load(f)
    except FileNotFoundError:
        return None


def save_cached_data(data: dict[str, list[dict]]) -> None:
    """Save PR data to cache file."""
    with open(CACHE_FILE, "w") as f:
        json.dump(data, f, indent=2)
    print(f"Cached data to {CACHE_FILE}", file=sys.stderr)


def generate_markdown(repos: dict[str, list[dict]]) -> str:
    """Generate markdown output from PR data."""
    # Sort repos by their first (oldest) PR's creation date, then by name
    sorted_repos = sorted(repos.items(), key=lambda x: (x[1][0]["createdAt"], x[0]))

    lines = []
    for repo_name, prs in sorted_repos:
        lines.append(f"# [{repo_name}](https://github.com/{repo_name})")
        for pr in prs:
            lines.append(f"- [{pr['title']}]({pr['url']}) {pr_meta(pr)}")
        lines.append("")

    return "\n".join(lines)


def main():
    cached_data = load_cached_data()
    print("Fetching PR data from GitHub...", file=sys.stderr)
    data = fetch_all_pr_data(cached_data)
    save_cached_data(data)

    markdown = generate_markdown(data)
    with open(OUTPUT_FILE, "w") as f:
        f.write(markdown)

    total_prs = sum(len(prs) for prs in data.values())
    print(f"Generated {OUTPUT_FILE} with {total_prs} PRs across {len(data)} public repositories")


if __name__ == "__main__":
    main()
