<#
.SYNOPSIS
  Prepares one brand for a GitHub Actions build: sets the version everywhere and writes
  client/src-tauri/tauri.build.json (the brand's name, id and icons).

  The update signature (.sig) is not made here: launchers only accept updates signed with the
  private update key, which never leaves the publisher's PC. scripts/finish-release.ps1 adds it
  to the finished (code-signed) installers.
#>
param(
  [Parameter(Mandatory = $true)][string]$Version,
  [Parameter(Mandatory = $true)][ValidateSet('iraqi', 'assem', 'swat')][string]$Brand
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$tauri = Join-Path $root 'client\src-tauri'
$utf8 = New-Object System.Text.UTF8Encoding $false

$Version = $Version.TrimStart('v')
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Version must look like 1.2.3 (got '$Version')" }

# version everywhere
$confPath = Join-Path $tauri 'tauri.conf.json'
[IO.File]::WriteAllText($confPath, [regex]::Replace((Get-Content $confPath -Raw), '"version": "[^"]+"', "`"version`": `"$Version`"", 1), $utf8)
$cargoPath = Join-Path $tauri 'Cargo.toml'
[IO.File]::WriteAllText($cargoPath, [regex]::Replace((Get-Content $cargoPath -Raw), '(?m)^version = "[^"]+"', "version = `"$Version`"", 1), $utf8)
$pkgPath = Join-Path $root 'client\package.json'
[IO.File]::WriteAllText($pkgPath, [regex]::Replace((Get-Content $pkgPath -Raw), '"version": "[^"]+"', "`"version`": `"$Version`"", 1), $utf8)

# the brand's overrides (name, id, icons) + no updater artifacts in CI (no key there)
$merged = @{}
$overlay = Join-Path $tauri "tauri.$Brand.json"
if (Test-Path $overlay) { (Get-Content $overlay -Raw | ConvertFrom-Json).PSObject.Properties | ForEach-Object { $merged[$_.Name] = $_.Value } }
$bundle = @{}
if ($merged.ContainsKey('bundle')) { $merged['bundle'].PSObject.Properties | ForEach-Object { $bundle[$_.Name] = $_.Value } }
$bundle['createUpdaterArtifacts'] = $false
$merged['bundle'] = $bundle
[IO.File]::WriteAllText((Join-Path $tauri 'tauri.build.json'), ($merged | ConvertTo-Json -Depth 10), $utf8)

$info = Get-Content (Join-Path $root "brands\$Brand\brand.json") -Raw | ConvertFrom-Json
if ($env:GITHUB_ENV) {
  "IRAQI_BRAND=$Brand" | Out-File $env:GITHUB_ENV -Append -Encoding utf8
  "IRAQI_BRAND_NAME=$($info.name)" | Out-File $env:GITHUB_ENV -Append -Encoding utf8
  "INSTALLER=$($info.product)_${Version}_x64-setup.exe" | Out-File $env:GITHUB_ENV -Append -Encoding utf8
}
Write-Host "Prepared $($info.name) $Version"
