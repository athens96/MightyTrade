#!/usr/bin/env bash
# 사용법:
#   ./scripts/bump-version.sh patch      # 0.1.0 -> 0.1.1
#   ./scripts/bump-version.sh minor      # 0.1.0 -> 0.2.0
#   ./scripts/bump-version.sh major      # 0.1.0 -> 1.0.0
#   ./scripts/bump-version.sh 0.2.0      # 지정 버전으로 설정
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

CUR="$(tr -d '[:space:]' < VERSION)"
IFS='.' read -r MAJ MIN PAT <<< "$CUR"

TARGET="${1:-}"
case "$TARGET" in
  major) NEXT="$((MAJ + 1)).0.0" ;;
  minor) NEXT="${MAJ}.$((MIN + 1)).0" ;;
  patch) NEXT="${MAJ}.${MIN}.$((PAT + 1))" ;;
  [0-9]*.[0-9]*.[0-9]*) NEXT="$TARGET" ;;
  *)
    echo "사용법: $0 <major|minor|patch|X.Y.Z> (현재: $CUR)" >&2
    exit 2
    ;;
esac

if ! [[ "$NEXT" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
  echo "올바른 버전을 입력하세요. 예: 0.9.0" >&2
  exit 2
fi

python3 - "$NEXT" <<'PY'
import json
from pathlib import Path
import re
import sys

version = sys.argv[1]
updates = {}
package = Path("client/package.json")
metadata = json.loads(package.read_text(encoding="utf-8"))
metadata["version"] = version
updates[package] = json.dumps(metadata, indent=2, ensure_ascii=False) + "\n"

lockfile = package.with_name("package-lock.json")
if lockfile.exists():
    lock = json.loads(lockfile.read_text(encoding="utf-8"))
    root = lock.get("packages", {}).get("")
    if not isinstance(root, dict) or root.get("name") != metadata["name"]:
        raise SystemExit("package-lock.json에서 클라이언트 패키지를 찾을 수 없습니다.")
    lock["version"] = root["version"] = version
    updates[lockfile] = json.dumps(lock, indent=2, ensure_ascii=False) + "\n"

cargo = Path("server-rs/Cargo.toml")
if cargo.exists():
    for path, header in [
        (cargo, r'\[package\]'),
        (cargo.with_name("Cargo.lock"), r'\[\[package\]\]'),
    ]:
        if not path.exists():
            continue
        content = path.read_text(encoding="utf-8")
        pattern = rf'(?m)^({header}\nname = "mighty-trade-server"\nversion = ")[^"]+"$'
        updated, count = re.subn(pattern, lambda m: m[1] + version + '"', content)
        if count != 1:
            raise SystemExit(f"{path}에서 서버 버전을 찾을 수 없습니다.")
        updates[path] = updated

# Check every target before writing any of them.
updates[Path("VERSION")] = version + "\n"
for path, content in updates.items():
    path.write_text(content, encoding="utf-8")
PY

echo "버전 갱신 완료: $CUR -> $NEXT (VERSION, 클라이언트·서버 패키지와 잠금 파일)"
