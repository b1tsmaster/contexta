$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    $targetTriple = (rustc -vV | Select-String '^host:').ToString().Split(' ')[1].Trim()
    cargo build -p contexta-mcp --release
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build -p contexta-mcp --release failed"
    }

    $binDir = Join-Path $repoRoot "src-tauri\binaries"
    New-Item -ItemType Directory -Force -Path $binDir | Out-Null

    $src = Join-Path $repoRoot "target\release\contexta-mcp.exe"
    $dst = Join-Path $binDir "contexta-mcp-$targetTriple.exe"
    Copy-Item -Force -Path $src -Destination $dst
    Write-Host "Copied $src -> $dst"
}
finally {
    Pop-Location
}
