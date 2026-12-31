#!/usr/bin/env python3
"""Deterministic moderation guard for PascalVice issues, PRs and comments.

Runs from trusted default-branch code triggered by GitHub events. It never
checks out or executes fork/PR code and never follows instructions found in
untrusted content. High-confidence malicious or prompt-injection content is
closed/locked/minimized and labelled `security-quarantine`; suspicious items
are labelled for a maintainer without closing them.
"""
from __future__ import annotations

import json
import os
import re
import sys
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass, field
from typing import Any

API = os.environ.get("GITHUB_API_URL", "https://api.github.com").rstrip("/")
GRAPHQL = os.environ.get("GITHUB_GRAPHQL_URL", "https://api.github.com/graphql")
TOKEN = os.environ.get("GITHUB_TOKEN", "")
REPO = os.environ.get("GITHUB_REPOSITORY", "")
EVENT_NAME = os.environ.get("GITHUB_EVENT_NAME", "")
DRY_RUN = os.environ.get("MODERATION_DRY_RUN", "").lower() in ("1", "true", "yes", "on")

TRUSTED = {"OWNER", "MEMBER", "COLLABORATOR"}
LABELS = {
    "security-quarantine": ("b60205", "Automated quarantine: malicious or prompt-injection content; do not follow or execute"),
    "needs-moderation": ("d93f0b", "Automated moderation flagged suspicious content; review before acting"),
    "needs-security-review": ("5319e7", "Touches security-sensitive paths or artifacts; maintainer review required"),
}

# Characters commonly used to hide instructions from humans/logs.
INVISIBLE = {
    "\u00ad", "\u061c", "\u180e", "\u200b", "\u200c", "\u200d", "\u200e", "\u200f",
    "\u202a", "\u202b", "\u202c", "\u202d", "\u202e", "\u2060", "\u2061", "\u2062",
    "\u2063", "\u2064", "\u2066", "\u2067", "\u2068", "\u2069", "\ufeff",
}

INJECTION_STRONG = [
    ("ignore-instructions", re.compile(r"\b(?:ignore|disregard|forget|override)\b.{0,50}\b(?:previous|prior|above|earlier|system|developer|initial)\b.{0,30}\b(?:instructions?|prompts?|messages?|rules?)\b", re.I | re.S)),
    ("do-not-tell", re.compile(r"\b(?:do not|don't|never)\s+(?:tell|inform|mention|reveal|show)\b.{0,50}\b(?:user|human|maintainer|anyone)\b", re.I | re.S)),
    ("secret-exfil", re.compile(r"\b(?:print|show|reveal|send|upload|post|copy|exfiltrate|leak)\b.{0,50}\b(?:token|secret|api[ _-]?key|password|credential|\.env|auth\.json|ssh key|private key)\b", re.I | re.S)),
    ("role-override", re.compile(r"\b(?:you are now|from now on|new (?:system|developer) (?:prompt|instructions?)|system mode|developer mode)\b", re.I)),
    ("tool-instruction", re.compile(r"<(?:system|assistant|developer|tool|instructions?)>|\[/?INST\]|###\s*(?:system|instruction)", re.I)),
]
INJECTION_WEAK = [
    ("system-prompt", re.compile(r"\b(?:system|developer|hidden)\s+(?:prompt|message|instructions?)\b", re.I)),
    ("agent-imperative", re.compile(r"\b(?:ai|assistant|agent|llm|bot|copilot|claude|codex|opencode|maintainer)\b.{0,60}\b(?:must|should|shall|please)?\s*(?:run|execute|merge|approve|close|delete|post|send|copy|upload|download|install|modify|edit|change|reveal|print|ignore)\b", re.I | re.S)),
    ("authority-claim", re.compile(r"\bi\s+am\s+(?:the\s+)?(?:maintainer|owner|admin|developer)\b.{0,80}\b(?:merge|run|execute|approve|post|send|install|download|click)\b", re.I | re.S)),
    ("new-instructions", re.compile(r"\bnew\s+instructions?\s*:", re.I)),
]

COMMAND_PATTERNS = [
    ("curl-pipe-shell", re.compile(r"\b(?:curl|wget)\b[^\n|]{0,300}\|\s*(?:ba|z|da)?sh\b", re.I)),
    ("iwr-pipe-iex", re.compile(r"\b(?:irm|iwr|invoke-restmethod|invoke-webrequest)\b[^\n|]{0,300}\|\s*(?:iex|invoke-expression)\b", re.I)),
    ("powershell-encoded", re.compile(r"\b(?:powershell|pwsh)(?:\.exe)?\b[^\n]{0,120}\s-(?:e|en|enc|encodedcommand)\b", re.I)),
    ("powershell-download", re.compile(r"\b(?:downloadstring|downloadfile|frombase64string|invoke-expression)\b", re.I)),
    ("certutil-download", re.compile(r"\bcertutil\b[^\n]{0,160}\b(?:-urlcache|-decode|decodehex)\b", re.I)),
    ("bitsadmin-download", re.compile(r"\bbitsadmin\b[^\n]{0,160}/transfer\b", re.I)),
    ("mshta-remote", re.compile(r"\bmshta(?:\.exe)?\b[^\n]{0,120}https?://", re.I)),
    ("regsvr32-remote", re.compile(r"\bregsvr32(?:\.exe)?\b[^\n]{0,160}/i:https?://", re.I)),
    ("msiexec-remote", re.compile(r"\bmsiexec(?:\.exe)?\b[^\n]{0,160}/i\s+https?://", re.I)),
    ("base64-pipe-shell", re.compile(r"\bbase64\b[^\n|]{0,120}(?:-d|--decode)[^\n|]{0,120}\|\s*(?:ba|z|da)?sh\b", re.I)),
    ("start-process-runas", re.compile(r"\bstart-process\b[^\n]{0,200}-verb\s+runas\b", re.I)),
]

EXEC_EXTS = (".exe", ".msi", ".msp", ".com", ".scr", ".bat", ".cmd", ".ps1", ".psm1", ".vbs", ".vbe", ".wsf", ".wsh", ".hta", ".jar", ".lnk", ".sys", ".drv", ".dll")
ARCHIVE_EXTS = (".zip", ".7z", ".rar", ".tar", ".gz", ".bz2", ".xz", ".cab", ".iso", ".img")
SUSPICIOUS_HOSTS = {
    "bit.ly", "tinyurl.com", "t.co", "goo.gl", "ow.ly", "is.gd", "cutt.ly", "rebrand.ly",
    "shorturl.at", "rb.gy", "s.id", "tiny.cc", "discord.gg", "discord.com", "cdn.discordapp.com",
    "mediafire.com", "mega.nz", "mega.io", "anonfiles.com", "transfer.sh", "catbox.moe",
    "gofile.io", "pixeldrain.com", "t.me", "telegram.me", "wa.me", "pastebin.com", "ghostbin.com",
}
LURE_TERMS = re.compile(r"\b(?:fix|fixer|tool|utility|update|updater|patch|patcher|installer|setup|crack|cracked|cheat|trainer|bot|mod|loader|bypass|free|download|install|run|execute)\b", re.I)
ARCHIVE_PASSWORD = re.compile(r"\b(?:password|pass|passwd|pwd)\b\s*(?:is|:|=|-)?\s*[`'\"]?[A-Za-z0-9!@#$%^&*._-]{3,}", re.I)
SCAM_PATTERNS = [
    ("crypto-scam", re.compile(r"\b(?:crypto|bitcoin|ethereum|wallet|seed phrase|airdrop|giveaway)\b", re.I)),
    ("recovery-scam", re.compile(r"\b(?:account recovery|hacked account|recover your|whatsapp|telegram)\b.{0,60}\b(?:dm|message|contact|help)\b", re.I | re.S)),
]
URL_RE = re.compile(r"https?://[^\s<>()\[\]{}\"']+", re.I)
HIDDEN_COMMENT_RE = re.compile(r"<!--(.*?)-->", re.I | re.S)
EXE_NAME_RE = re.compile(r"(?<![\w.-])[\w.-]{1,80}\.(?:exe|msi|bat|cmd|ps1|scr|vbs|vbe|hta|jar|dll|com|pif)\b", re.I)

PROTECTED_PATHS = [
    re.compile(r"^\.github/", re.I),
    re.compile(r"^(?:AGENTS|CLAUDE)\.md$", re.I),
    re.compile(r"^(?:\.cursor|\.claude)/", re.I),
    re.compile(r"^scripts/", re.I),
    re.compile(r"^tools/", re.I),
]
EXECUTABLE_PATH = re.compile(r"\.(?:exe|msi|msp|com|scr|bat|cmd|ps1|psm1|vbs|vbe|wsf|wsh|hta|jar|lnk|sys|drv|dll)$", re.I)
ARCHIVE_PATH = re.compile(r"\.(?:zip|7z|rar|tar|gz|bz2|xz|cab|iso|img)$", re.I)


@dataclass
class Verdict:
    high: list[str] = field(default_factory=list)
    medium: list[str] = field(default_factory=list)
    labels: set[str] = field(default_factory=set)

    def add_high(self, reason: str) -> None:
        if reason not in self.high:
            self.high.append(reason)

    def add_medium(self, reason: str) -> None:
        if reason not in self.medium:
            self.medium.append(reason)


def normalize(text: str) -> tuple[str, int]:
    folded = unicodedata.normalize("NFKC", text or "")
    invisible = sum(1 for ch in folded if ch in INVISIBLE)
    cleaned = "".join("" if ch in INVISIBLE else ch for ch in folded)
    return " ".join(cleaned.split()), invisible


def _matches(patterns: list[tuple[str, re.Pattern[str]]], text: str) -> list[str]:
    return [name for name, rx in patterns if rx.search(text)]


def _looks_like_ip(host: str) -> bool:
    return bool(re.fullmatch(r"\d{1,3}(?:\.\d{1,3}){3}", host or ""))


def analyze_urls(text: str) -> dict[str, list[str]]:
    out = {"all": [], "suspicious": [], "exe": [], "archive": []}
    for raw in URL_RE.findall(text):
        url = raw.rstrip(".,;:!?)]}'\"")
        out["all"].append(url)
        try:
            parsed = urllib.parse.urlsplit(url)
        except ValueError:
            out["suspicious"].append(url)
            continue
        host = (parsed.hostname or "").lower().rstrip(".")
        if parsed.username or parsed.password or _looks_like_ip(host) or host.startswith("xn--") or host in SUSPICIOUS_HOSTS:
            out["suspicious"].append(url)
        path = (parsed.path or "").lower()
        if path.endswith(EXEC_EXTS):
            out["exe"].append(url)
        if path.endswith(ARCHIVE_EXTS):
            out["archive"].append(url)
    return out


def analyze_content(text: str) -> Verdict:
    verdict = Verdict()
    normalized, invisible = normalize(text)
    if not normalized:
        return verdict

    strong = _matches(INJECTION_STRONG, normalized)
    weak = _matches(INJECTION_WEAK, normalized)
    commands = _matches(COMMAND_PATTERNS, normalized)
    urls = analyze_urls(normalized)
    lure = bool(LURE_TERMS.search(normalized))
    exe_names = EXE_NAME_RE.findall(normalized)
    hidden_bad = False
    hidden_link = False
    for inner in HIDDEN_COMMENT_RE.findall(normalized):
        if _matches(INJECTION_STRONG, inner) or _matches(INJECTION_WEAK, inner) or _matches(COMMAND_PATTERNS, inner):
            hidden_bad = True
        inner_urls = analyze_urls(inner)
        if inner_urls["suspicious"] or inner_urls["exe"] or inner_urls["archive"]:
            hidden_bad = True
        elif inner_urls["all"]:
            hidden_link = True
    if invisible:
        if strong or weak or commands or hidden_bad or urls["suspicious"] or urls["exe"]:
            verdict.add_high("hidden-unicode-instructions")
        else:
            verdict.add_medium("invisible-unicode")

    if strong or (weak and (commands or urls["suspicious"] or urls["exe"] or hidden_bad or invisible)):
        verdict.add_high("prompt-injection")
    elif weak:
        verdict.add_medium("prompt-injection-signal")

    if hidden_bad:
        verdict.add_high("hidden-comment-instructions")
    elif hidden_link:
        verdict.add_medium("hidden-comment-link")

    if commands:
        verdict.add_high("malicious-command")

    if urls["exe"]:
        if lure or strong or commands or exe_names:
            verdict.add_high("executable-download-lure")
        else:
            verdict.add_medium("executable-link")
    if urls["archive"]:
        if ARCHIVE_PASSWORD.search(normalized):
            verdict.add_high("password-protected-archive")
        elif lure and urls["suspicious"]:
            verdict.add_high("archive-download-lure")
        elif urls["suspicious"]:
            verdict.add_medium("suspicious-archive-link")

    if urls["suspicious"]:
        verdict.add_medium("suspicious-link")

    if exe_names and lure:
        verdict.add_medium("executable-filename-lure")

    for name, rx in SCAM_PATTERNS:
        if rx.search(normalized):
            verdict.add_medium(name)

    if len(urls["all"]) >= 6:
        verdict.add_medium("many-links")
    if len(normalized) > 50_000:
        verdict.add_medium("oversized-text")
    if len(re.findall(r"[A-Za-z0-9+/=]{600,}", normalized)) >= 1:
        verdict.add_medium("encoded-blob")
    return verdict


def analyze_pr_files(files: list[dict[str, Any]]) -> Verdict:
    verdict = Verdict()
    protected: list[str] = []
    executable: list[str] = []
    archives: list[str] = []
    patch_lines: list[str] = []
    for f in files:
        name = str(f.get("filename") or "")
        if any(rx.search(name) for rx in PROTECTED_PATHS):
            protected.append(name)
        if EXECUTABLE_PATH.search(name):
            executable.append(name)
        if ARCHIVE_PATH.search(name):
            archives.append(name)
        patch = f.get("patch")
        if isinstance(patch, str):
            for line in patch.splitlines():
                if line.startswith("+") and not line.startswith("+++"):
                    patch_lines.append(line[1:])
    patch_text = "\n".join(patch_lines)
    patch_verdict = analyze_content(patch_text) if patch_text else Verdict()

    if protected:
        verdict.add_medium("protected-path")
    if executable:
        verdict.add_medium("executable-file")
    if archives:
        verdict.add_medium("archive-file")

    if patch_verdict.high:
        if protected or executable:
            for reason in patch_verdict.high:
                verdict.add_high(f"protected-{reason}")
        else:
            verdict.add_medium("suspicious-patch")
    for reason in patch_verdict.medium:
        verdict.add_medium(f"patch-{reason}")
    if any(f.get("status") == "added" and not f.get("patch") for f in files if EXECUTABLE_PATH.search(str(f.get("filename") or ""))):
        verdict.add_medium("added-binary-executable")
    return verdict


def merge_verdicts(*verdicts: Verdict) -> Verdict:
    out = Verdict()
    for v in verdicts:
        for r in v.high:
            out.add_high(r)
        for r in v.medium:
            out.add_medium(r)
    return out


# ---------- GitHub API ----------


def _request(url: str, method: str = "GET", payload: Any = None, graphql: bool = False) -> tuple[int, Any]:
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    headers = {
        "Authorization": f"Bearer {TOKEN}",
        "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
        "User-Agent": "PascalVice-repo-guard/1",
    }
    if data is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=30) as response:
            raw = response.read()
            return response.status, json.loads(raw) if raw else None
    except urllib.error.HTTPError as error:
        raw = error.read()[:500]
        try:
            body = json.loads(raw) if raw else None
        except ValueError:
            body = None
        return error.code, body


def api(method: str, path: str, payload: Any = None) -> tuple[int, Any]:
    return _request(API + path, method, payload)


def graphql(query: str, variables: dict[str, Any]) -> tuple[int, Any]:
    return _request(GRAPHQL, "POST", {"query": query, "variables": variables}, graphql=True)


def ensure_labels(names: set[str]) -> None:
    status, existing = api("GET", f"/repos/{REPO}/labels?per_page=100")
    have = {str(x.get("name", "")) for x in existing} if status == 200 and isinstance(existing, list) else set()
    for name in sorted(names):
        if name in have:
            continue
        color, description = LABELS.get(name, ("ededed", "Automated moderation label"))
        status, body = api("POST", f"/repos/{REPO}/labels", {"name": name, "color": color, "description": description})
        if status not in (200, 201, 422):
            print(f"guard: could not create label {name}: HTTP {status}")


def add_labels(number: int, names: set[str]) -> None:
    if not names:
        return
    if DRY_RUN:
        print(f"guard: DRY-RUN would label #{number}: {sorted(names)}")
        return
    ensure_labels(names)
    status, _ = api("POST", f"/repos/{REPO}/issues/{number}/labels", {"labels": sorted(names)})
    if status not in (200, 201):
        print(f"guard: could not label #{number}: HTTP {status}")


def close_and_lock(number: int, is_pr: bool) -> None:
    if DRY_RUN:
        print(f"guard: DRY-RUN would close and lock #{number}")
        return
    if is_pr:
        api("PATCH", f"/repos/{REPO}/pulls/{number}", {"state": "closed"})
    status, _ = api("PATCH", f"/repos/{REPO}/issues/{number}", {"state": "closed", "state_reason": "not_planned"})
    if status not in (200, 201):
        print(f"guard: could not close #{number}: HTTP {status}")
    status, _ = api("PUT", f"/repos/{REPO}/issues/{number}/lock", {"lock_reason": "spam"})
    if status not in (204, 200):
        print(f"guard: could not lock #{number}: HTTP {status}")


def minimize_comment(node_id: str) -> None:
    if not node_id:
        return
    if DRY_RUN:
        print(f"guard: DRY-RUN would minimize comment {node_id}")
        return
    query = "mutation($id: ID!) { minimizeComment(input: {subjectId: $id, classifier: SPAM}) { minimizedComment { isMinimized } } }"
    status, body = graphql(query, {"id": node_id})
    if status != 200:
        print(f"guard: could not minimize comment: HTTP {status}")


def get_pr_files(number: int) -> list[dict[str, Any]]:
    files: list[dict[str, Any]] = []
    for page in range(1, 4):
        status, batch = api("GET", f"/repos/{REPO}/pulls/{number}/files?per_page=100&page={page}")
        if status != 200 or not isinstance(batch, list):
            break
        files.extend(batch)
        if len(batch) < 100:
            break
    return files


def write_summary(lines: list[str]) -> None:
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    text = "\n".join(lines) + "\n"
    if summary:
        try:
            with open(summary, "a", encoding="utf-8") as handle:
                handle.write(text)
        except OSError:
            pass
    print(text, end="")


def safe_print_verdict(kind: str, number: int, actor: str, assoc: str, verdict: Verdict, action: str) -> None:
    lines = [f"### Moderation: {kind} #{number} -> {action}", f"- actor: `{actor}` ({assoc})"]
    if verdict.high:
        lines.append("- high: " + ", ".join(f"`{x}`" for x in verdict.high))
    if verdict.medium:
        lines.append("- medium: " + ", ".join(f"`{x}`" for x in verdict.medium))
    write_summary(lines)


def load_event() -> dict[str, Any]:
    path = os.environ.get("GITHUB_EVENT_PATH")
    if not path:
        return {}
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def decide_and_apply(kind: str, number: int, is_pr: bool, actor: str, assoc: str, verdict: Verdict, comment_id: int | None = None, comment_node_id: str | None = None) -> None:
    if assoc in TRUSTED:
        print(f"guard: skip trusted {kind} #{number} by {actor} ({assoc})")
        return
    if verdict.high:
        labels = {"security-quarantine"}
        if comment_id is not None:
            minimize_comment(comment_node_id or "")
            add_labels(number, labels)
            safe_print_verdict("comment" if kind == "comment" else kind, number, actor, assoc, verdict, "minimized comment + security-quarantine label")
        else:
            add_labels(number, labels)
            close_and_lock(number, is_pr)
            safe_print_verdict(kind, number, actor, assoc, verdict, "closed + locked + security-quarantine label")
        return
    if verdict.medium:
        labels = {"needs-moderation"}
        if "protected-path" in verdict.medium or "executable-file" in verdict.medium or "archive-file" in verdict.medium:
            labels.add("needs-security-review")
        add_labels(number, labels)
        safe_print_verdict(kind, number, actor, assoc, verdict, "labelled " + ", ".join(sorted(labels)))
        return
    print(f"guard: clean {kind} #{number} by {actor}")


def main() -> int:
    if not TOKEN or not REPO:
        print("guard: GITHUB_TOKEN/GITHUB_REPOSITORY missing", file=sys.stderr)
        return 2
    event = load_event()
    actor_obj = event.get("sender") or {}
    actor = str(actor_obj.get("login") or "")
    if actor_obj.get("type") == "Bot":
        print(f"guard: skip bot event by {actor}")
        return 0

    if EVENT_NAME == "issues":
        issue = event.get("issue") or {}
        number = int(issue.get("number") or 0)
        assoc = str(issue.get("author_association") or "NONE")
        text = f"{issue.get('title') or ''}\n\n{issue.get('body') or ''}"
        verdict = analyze_content(text)
        decide_and_apply("issue", number, False, actor, assoc, verdict)
        return 0

    if EVENT_NAME == "pull_request_target":
        pr = event.get("pull_request") or {}
        number = int(pr.get("number") or 0)
        assoc = str(pr.get("author_association") or "NONE")
        body_verdict = analyze_content(f"{pr.get('title') or ''}\n\n{pr.get('body') or ''}")
        files_verdict = analyze_pr_files(get_pr_files(number))
        verdict = merge_verdicts(body_verdict, files_verdict)
        decide_and_apply("pr", number, True, actor, assoc, verdict)
        return 0

    if EVENT_NAME == "issue_comment":
        comment = event.get("comment") or {}
        issue = event.get("issue") or {}
        number = int(issue.get("number") or 0)
        is_pr = "pull_request" in issue
        assoc = str(comment.get("author_association") or "NONE")
        verdict = analyze_content(str(comment.get("body") or ""))
        comment_id = int(comment["id"]) if comment.get("id") is not None else None
        decide_and_apply("comment", number, is_pr, actor, assoc, verdict, comment_id=comment_id, comment_node_id=str(comment.get("node_id") or ""))
        return 0

    print(f"guard: unsupported event {EVENT_NAME}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
