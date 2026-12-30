#!/usr/bin/env bash
# Use a successful main build to generate a baseline on this job's own machine.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
target=${1:?provide the native target}
mkdir -p target
work=$(mktemp -d "$PWD/target/memoir-baseline.XXXXXXXX")
trap 'rm -r -- "$work"' EXIT
selected=
while IFS=$'\t' read -r run revision; do
    artifact=$(gh api --paginate "repos/illegalstudio/elephc/actions/runs/$run/artifacts?per_page=100" \
        --jq ".artifacts[] | select(.expired == false and (.name | startswith(\"elephc-dev-$target-$revision-\"))) | .name" | tail -1)
    [[ -n "$artifact" ]] || continue
    gh run download "$run" --repo illegalstudio/elephc --name "$artifact" --dir "$work"
    selected=$revision
    break
done < <(gh run list --repo illegalstudio/elephc --workflow ci.yml --branch main \
    --status success --limit 5 --json databaseId,headSha --jq '.[] | [.databaseId,.headSha] | @tsv')
[[ -n "$selected" ]] || { echo "No retained main compiler artifact for $target" >&2; exit 1; }
python3 - "$work" <<'PY'
import hashlib
from pathlib import Path
import sys
work = Path(sys.argv[1])
archives = list(work.glob("*.tar.gz"))
assert len(archives) == 1, archives
archive = archives[0]
expected = Path(str(archive) + ".sha256").read_text().split()[0]
with archive.open("rb") as stream:
    digest = hashlib.sha256()
    for block in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(block)
    assert digest.hexdigest() == expected, "main artifact checksum"
PY
archives=("$work"/*.tar.gz)
tar -xzf "${archives[0]}" -C "$work" elephc build-manifest.json
python3 - "${archives[0]}" "$work" <<'PY'
from pathlib import Path
import re
import shutil
import sys
import tarfile
with tarfile.open(sys.argv[1]) as archive:
    for member in archive:
        if member.isfile() and re.fullmatch(r"libelephc_[a-z0-9_]+\.a", member.name):
            with archive.extractfile(member) as source, (Path(sys.argv[2]) / member.name).open("wb") as output:
                shutil.copyfileobj(source, output)
assert (Path(sys.argv[2]) / "libelephc_magician.a").is_file(), "main Magician bridge missing"
PY
python3 - "$work/build-manifest.json" "$selected" "$target" <<'PY'
import json
from pathlib import Path
import sys
manifest = json.loads(Path(sys.argv[1]).read_text())
assert manifest["sha"] == sys.argv[2], "main revision"
assert manifest["target"] == sys.argv[3], "main target"
assert manifest["profile"] == "debug", "main compiler profile"
PY
mkdir -p target/memoir-baseline
cp "$work/elephc" "$work/build-manifest.json" target/memoir-baseline/
cp "$work"/libelephc_*.a target/memoir-baseline/
chmod +x target/memoir-baseline/elephc
