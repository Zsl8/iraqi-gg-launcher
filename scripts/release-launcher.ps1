<#
.SYNOPSIS
  Build signed launcher releases: iraqi.gg, AssemBoost, SWAT Store (same app, different look).

.DESCRIPTION
  Sets the version everywhere, builds the NSIS installer of each brand with the server address
  baked in, signs it with the updater key, and prints the files to upload on
  Dashboard -> Launchers -> <brand> -> Publish.

  Brands live in brands/<id>/ (brand.json, brand.ts, theme.css, artwork) and
  client/src-tauri/tauri.<id>.json (app name, id, icons). Each brand installs as its own app,
  with its own update channel and download link (/download, /download/assem, /download/swat).

  The FIRST public installer of each brand must be built with this script too: launchers only
  update to installers signed with the same key, so keep the key file safe and backed up.

.EXAMPLE
  .\scripts\release-launcher.ps1 -Version 0.2.0 -Api https://api.iraqi.gg -Brand all
.EXAMPLE
  .\scripts\release-launcher.ps1 -Version 0.2.1 -Api https://api.iraqi.gg -Brand swat
#>
param(
  [Parameter(Mandatory = $true)][string]$Version,
  [Parameter(Mandatory = $true)][string]$Api,
  [ValidateSet('iraqi', 'assem', 'swat', 'all')][string]$Brand = 'iraqi',
  [string]$KeyPath = "$env:USERPROFILE\.tauri\iraqi-gg-updater.key",
  # Only for testing against http://127.0.0.1 — never ship a build made with this.
  [switch]$LocalTest
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$client = Join-Path $root 'client'
$tauri = Join-Path $client 'src-tauri'
$utf8 = New-Object System.Text.UTF8Encoding $false

if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Version must look like 1.2.3" }
$Api = $Api.TrimEnd('/')
if (-not $LocalTest -and -not $Api.StartsWith('https://')) { throw "The server address must start with https:// (use -LocalTest only for local testing)" }
if (-not (Test-Path $KeyPath)) { throw "Updater key not found at $KeyPath" }
$brands = if ($Brand -eq 'all') { @('iraqi', 'assem', 'swat') } else { @($Brand) }

# --- version everywhere (shared by all brands) --------------------------------
$confPath = Join-Path $tauri 'tauri.conf.json'
$old = (Get-Content $confPath -Raw | ConvertFrom-Json).version
if (-not ([version]$Version -gt [version]$old) -and $Version -ne $old) { throw "Version $Version is older than the current $old" }
$confText = [regex]::Replace((Get-Content $confPath -Raw), '"version": "[^"]+"', "`"version`": `"$Version`"", 1)
[System.IO.File]::WriteAllText($confPath, $confText, $utf8)
$cargoPath = Join-Path $tauri 'Cargo.toml'
$cargo = [regex]::Replace((Get-Content $cargoPath -Raw), '(?m)^version = "[^"]+"', "version = `"$Version`"", 1)
[System.IO.File]::WriteAllText($cargoPath, $cargo, $utf8)
$pkgPath = Join-Path $client 'package.json'
$pkg = [regex]::Replace((Get-Content $pkgPath -Raw), '"version": "[^"]+"', "`"version`": `"$Version`"", 1)
[System.IO.File]::WriteAllText($pkgPath, $pkg, $utf8)

# --- build + sign each brand ----------------------------------------------------
$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content $KeyPath -Raw
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ''
$env:IRAQI_API = $Api
$built = @()
try {
  foreach ($b in $brands) {
    $info = Get-Content (Join-Path $root "brands\$b\brand.json") -Raw | ConvertFrom-Json
    Write-Host "`n=== Building $($info.name) launcher $Version ===" -ForegroundColor Cyan
    $env:IRAQI_BRAND = $b
    $env:IRAQI_BRAND_NAME = $info.name

    # one merged override file: the brand (name, id, icons) + the local-test switch
    $merged = @{}
    $overlay = Join-Path $tauri "tauri.$b.json"
    if (Test-Path $overlay) { (Get-Content $overlay -Raw | ConvertFrom-Json).PSObject.Properties | ForEach-Object { $merged[$_.Name] = $_.Value } }
    if ($LocalTest) { $merged['plugins'] = @{ updater = @{ dangerousInsecureTransportProtocol = $true } } }
    $buildConf = Join-Path $tauri 'tauri.build.json'
    [System.IO.File]::WriteAllText($buildConf, ($merged | ConvertTo-Json -Depth 10), $utf8)

    Push-Location $client
    try {
      # the build prints progress on stderr; only its exit code means failure
      $ErrorActionPreference = 'Continue'
      npx tauri build --config src-tauri/tauri.build.json 2>&1 | ForEach-Object { "$_" }
      $code = $LASTEXITCODE
      $ErrorActionPreference = 'Stop'
      if ($code -ne 0) { throw "tauri build failed for $b (exit $code)" }
    } finally { Pop-Location }

    $exe = Join-Path $root "target\release\bundle\nsis\$($info.product)_${Version}_x64-setup.exe"
    if (-not (Test-Path $exe) -or -not (Test-Path "$exe.sig")) { throw "Build finished but $exe / .sig are missing" }
    $built += [pscustomobject]@{ Name = $info.name; Brand = $b; Exe = $exe; Hash = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower() }
  }
} finally {
  Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY, Env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD, Env:IRAQI_BRAND, Env:IRAQI_BRAND_NAME -ErrorAction SilentlyContinue
  Remove-Item (Join-Path $tauri 'tauri.build.json') -ErrorAction SilentlyContinue
}

Write-Host ""
Write-Host "Launcher $Version built and signed (server: $Api)" -ForegroundColor Green
foreach ($x in $built) {
  Write-Host ""
  Write-Host "  $($x.Name)  ->  Dashboard -> Launchers -> $($x.Name)" -ForegroundColor White
  Write-Host "    Installer : $($x.Exe)"
  Write-Host "    Signature : $($x.Exe).sig"
  Write-Host "    SHA-256   : $($x.Hash)"
}
Write-Host ""
if ($LocalTest) { Write-Host "LOCAL TEST BUILD - accepts updates over plain http. Do not give it to players." -ForegroundColor Yellow }
