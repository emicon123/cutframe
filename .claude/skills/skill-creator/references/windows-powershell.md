# Running skill-creator on Windows (PowerShell)

Project addition to the upstream Anthropic `skill-creator` (not part of `anthropics/skills`). The
commands in `SKILL.md` are written for a POSIX shell; this repository is developed on Windows
10/11 with PowerShell. The Python scripts themselves are cross-platform — only the shell commands
below change.

## Command equivalents

| POSIX in `SKILL.md` | PowerShell |
|---|---|
| `python3 …` | `python …` (or `py -3 …`) |
| `/tmp/foo`, `~/Downloads/foo` | `$env:TEMP\foo`, `$env:USERPROFILE\Downloads\foo` |
| `cp -r src dst` | `Copy-Item -Recurse src dst` |
| `open file.html` | `Start-Process file.html` |
| `nohup cmd … > /dev/null 2>&1 &` + `$!` | `Start-Process` with `-PassThru` (see below) |
| `kill $PID` | `Stop-Process -Id $PID` |

Quote paths that contain spaces. Write generated text files as UTF-8
(`Set-Content -Path x -Encoding utf8`), not with `>` (Windows PowerShell 5 writes UTF-16).

## Background viewer

Start the review server without blocking the shell and keep the process handle:

```powershell
$viewer = Start-Process python -PassThru -ArgumentList @(
  "<skill-creator-path>\eval-viewer\generate_review.py",
  "<workspace>\iteration-N",
  "--skill-name", "my-skill",
  "--benchmark", "<workspace>\iteration-N\benchmark.json"
)
# when finished:
Stop-Process -Id $viewer.Id
```

For iteration 2+ add `"--previous-workspace", "<workspace>\iteration-<N-1>"`.

If no browser opens (or there is no display), write a standalone file and open it:

```powershell
python "<skill-creator-path>\eval-viewer\generate_review.py" `
  "<workspace>\iteration-N" --skill-name "my-skill" `
  --benchmark "<workspace>\iteration-N\benchmark.json" `
  --static "<workspace>\iteration-N\review.html"
Start-Process "<workspace>\iteration-N\review.html"
```

## Workspace location

Use a folder you are allowed to write to outside the repository, e.g. a sibling of the scratchpad:
`$env:LOCALAPPDATA\Temp\opencode\<skill-name>-workspace\iteration-1\…`. Keep the iteration layout
described in `SKILL.md` unchanged so the viewer and the aggregation script find it.

## Scripts must run from the skill-creator directory

`scripts` is a Python package (`python -m scripts.…`), so set the working directory first:

```powershell
Set-Location .claude\skills\skill-creator
python -m scripts.aggregate_benchmark "<workspace>\iteration-1" --skill-name "my-skill"
```

The same applies to `scripts.package_skill`, `scripts.run_eval` and `scripts.run_loop` (the last
two also need the `claude` CLI on `PATH`). `quick_validate.py` is a plain script:

```powershell
python .claude\skills\skill-creator\scripts\quick_validate.py <path-to-skill-folder>
```
