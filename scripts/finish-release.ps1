<#
.SYNOPSIS
  Finishes a release built on GitHub: downloads the code-signed installers of a "Build launchers"
  run and adds the update signature (.sig) with the private update key, which stays on this PC.

.DESCRIPTION
  The result is, per brand, <Product>_<version>_x64-setup.exe + .exe.sig, ready to publish on the
  store's dashboard (Launchers -> <brand> -> Publish). Launchers only install updates whose .sig
  matches the public key in client/src-tauri/tauri.conf.json.

  Needs the GitHub CLI (gh), signed in, and Node.js.

.EXAMPLE
  .\scripts\finish-release.ps1                     # newest successful run, signed installers
.EXAMPLE
  .\scripts\finish-release.ps1 -RunId 123456789 -AllowUnsigned   # before SignPath is set up
#>
param(
  [string]$RunId,
  [string]$Repo = 'Zsl8/iraqi-gg-launcher',
  [string]$KeyPath = "$env:USERPROFILE\.tauri\iraqi-gg-updater.key",
  [string]$Out,
  # use the installers without a code signature (Windows shows "Windows protected your PC")
  [switch]$AllowUnsigned
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$client = Join-Path $root 'client'
if (-not (Test-Path $KeyPath)) { throw "Update key not found at $KeyPath" }
if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw 'The GitHub CLI (gh) is needed: https://cli.github.com' }

if (-not $RunId) {
  $RunId = gh run list -R $Repo -w build.yml -s success -L 1 --json databaseId --jq '.[0].databaseId'
  if (-not $RunId) { throw "No successful 'Build launchers' run in $Repo yet" }
}
if (-not $Out) { $Out = Join-Path $root "dist\release-$RunId" }
if (Test-Path $Out) { Remove-Item $Out -Recurse -Force }
New-Item -ItemType Directory -Force $Out | Out-Null

Write-Host "==> downloading run $RunId from $Repo" -ForegroundColor Yellow
$ErrorActionPreference = 'Continue'
gh run download $RunId -R $Repo -p 'signed-*' -D $Out 2>$null
$ErrorActionPreference = 'Stop'
$exes = @(Get-ChildItem $Out -Recurse -Filter '*-setup.exe')
if (-not $exes.Count) {
  if (-not $AllowUnsigned) { throw "Run $RunId has no code-signed installers (is SignPath set up?). Use -AllowUnsigned to continue without." }
  gh run download $RunId -R $Repo -p 'unsigned-*' -D $Out
  $exes = @(Get-ChildItem $Out -Recurse -Filter '*-setup.exe')
}
if (-not $exes.Count) { throw "Run $RunId has no installers" }

foreach ($exe in $exes) {
  $sig = Get-AuthenticodeSignature $exe.FullName
  if ($sig.Status -ne 'Valid' -and -not $AllowUnsigned) { throw "$($exe.Name) has no valid code signature ($($sig.Status))" }
  $exe | Add-Member -NotePropertyName Signer -NotePropertyValue $(if ($sig.Status -eq 'Valid') { $sig.SignerCertificate.Subject } else { 'not code-signed' })
}

# the update signature, made over the final installer bytes (after code signing)
if (-not (Test-Path (Join-Path $client 'node_modules\.bin\tauri.cmd'))) { Push-Location $client; npm ci --silent; Pop-Location }
$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content $KeyPath -Raw
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ''
try {
  Push-Location $client
  foreach ($exe in $exes) {
    # launchers require the signature to name the version (requireSignedVersion)
    if ($exe.Name -notmatch '_(\d+\.\d+\.\d+)_x64-setup\.exe$') { throw "No version in the file name $($exe.Name)" }
    $ver = $Matches[1]
    $ErrorActionPreference = 'Continue'
    npx tauri signer sign --app-version $ver $exe.FullName 2>&1 | Out-Null
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($code -ne 0 -or -not (Test-Path "$($exe.FullName).sig")) { throw "Could not make the update signature for $($exe.Name)" }
  }
} finally {
  Pop-Location
  Remove-Item Env:TAURI_SIGNING_PRIVATE_KEY, Env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD -ErrorAction SilentlyContinue
}

Write-Host ''
Write-Host 'Ready to publish (Dashboard -> Launchers -> brand -> Publish):' -ForegroundColor Green
foreach ($exe in $exes) {
  Write-Host "  $($exe.FullName)"
  Write-Host "  $($exe.FullName).sig"
  Write-Host "    code signature: $($exe.Signer)" -ForegroundColor DarkGray
}
