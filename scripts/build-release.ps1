param(
    [string]$Version,
    [string]$Makensis = $env:MAKENSIS
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root

try {
    if (-not $Version) {
        $match = Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
        if (-not $match) { throw "Could not read the version from Cargo.toml" }
        $Version = $match.Matches[0].Groups[1].Value
    }

    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

    New-Item -ItemType Directory -Force "dist" | Out-Null
    Copy-Item "target\release\crafty.exe" "dist\crafty-windows-portable.exe" -Force

    if (-not $Makensis) {
        $cmd = Get-Command makensis -ErrorAction SilentlyContinue
        if ($cmd) { $Makensis = $cmd.Source }
    }
    if (-not $Makensis) {
        foreach ($candidate in @(
            "$env:ProgramFiles\NSIS\makensis.exe",
            "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
        )) {
            if (Test-Path $candidate) { $Makensis = $candidate; break }
        }
    }
    if (-not $Makensis) {
        throw "makensis.exe not found. Install NSIS or set the MAKENSIS environment variable."
    }

    & $Makensis "/V2" "/DAPP_VERSION=$Version" "installer\crafty.nsi"
    if ($LASTEXITCODE -ne 0) { throw "makensis failed with exit code $LASTEXITCODE" }

    $rows = Get-ChildItem "dist" -File |
        Where-Object { $_.Name -in @("crafty-windows-portable.exe", "crafty-installer.exe") } |
        ForEach-Object {
            $hash = (Get-FileHash $_.FullName -Algorithm SHA256).Hash
            [pscustomobject]@{ File = $_.Name; Size = $_.Length; SHA256 = $hash }
        }
    $rows | Format-Table -AutoSize
    $rows | ForEach-Object { "$($_.SHA256)  $($_.File)" } |
        Set-Content "dist\SHA256SUMS.txt" -Encoding ascii
}
finally {
    Pop-Location
}
