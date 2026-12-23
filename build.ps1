# Release build + keep ./seppia-launcher.exe in repo root up to date.
# The binary copy is committed only when it actually changed.
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

& "$env:USERPROFILE\.cargo\bin\cargo.exe" build --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Copy-Item target\release\seppia-launcher.exe seppia-launcher.exe -Force

if (git status --porcelain -- seppia-launcher.exe) {
    git add seppia-launcher.exe
    git commit -m "Update seppia-launcher.exe (rebuild)"
} else {
    Write-Output "binary unchanged - no commit"
}
