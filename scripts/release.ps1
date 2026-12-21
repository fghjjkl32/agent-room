# Builds the Windows release files (PowerShell 7, on Windows):
#   dist/AgentRoom-<ver>-windows-<arch>-setup.exe   NSIS installer, per-user (no administrator)
#   dist/AgentRoom-<ver>-windows-<arch>.zip         agent-room-app.exe + agent-room.exe, for install.ps1
#   and a <file>.sha256 next to each, in the `shasum -a 256` format.
#
#   pwsh scripts/release.ps1                 # x64
#   pwsh scripts/release.ps1 -Arches x64,arm64
#
# The Windows counterpart of scripts/release.sh. RELEASE_TAG (or GITHUB_REF_NAME), when it is a
# v* tag, must match the version. The CLI is bundled as a Tauri sidecar (tauri.windows.conf.json
# `externalBin`), so the installer puts agent-room.exe next to agent-room-app.exe, where the app
# looks for it.
param(
  [string[]]$Arches = @($(if ($env:ARCHES) { $env:ARCHES -split '[ ,]+' } else { 'x64' }))
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root
$Dist = Join-Path $Root 'dist'

function Get-FirstMatch([string]$Path, [string]$Pattern) {
  foreach ($line in Get-Content -LiteralPath $Path) {
    if ($line -match $Pattern) { return $Matches[1] }
  }
  return ''
}

# One version everywhere: Cargo workspace, tauri.conf.json, app/package.json, src-tauri/Cargo.toml.
$vCargo = Get-FirstMatch 'Cargo.toml' '^version = "(.*)"$'
$vTauri = Get-FirstMatch 'app/src-tauri/tauri.conf.json' '^  "version": "(.*)",$'
$vNpm = Get-FirstMatch 'app/package.json' '^  "version": "(.*)",$'
$vShell = Get-FirstMatch 'app/src-tauri/Cargo.toml' '^version = "(.*)"$'
if (-not $vCargo -or $vCargo -ne $vTauri -or $vCargo -ne $vNpm -or $vCargo -ne $vShell) {
  throw "버전이 서로 다릅니다: Cargo.toml $vCargo, tauri.conf.json $vTauri, package.json $vNpm, src-tauri/Cargo.toml $vShell"
}
$Version = $vCargo
$Tag = $env:RELEASE_TAG
if (-not $Tag) { $Tag = $env:GITHUB_REF_NAME }
if ($Tag -notlike 'v*') { $Tag = '' } # a branch name (manual run) is not a version tag
if ($Tag -and $Tag.Substring(1) -ne $Version) {
  throw "태그 ${Tag}와 버전 ${Version}이 다릅니다."
}

New-Item -ItemType Directory -Force -Path $Dist | Out-Null
if (-not (Test-Path 'app/node_modules')) {
  Push-Location app
  try { npm ci --no-audit --no-fund } finally { Pop-Location }
}

foreach ($arch in $Arches) {
  switch ($arch) {
    'x64' { $target = 'x86_64-pc-windows-msvc' }
    'arm64' { $target = 'aarch64-pc-windows-msvc' }
    default { throw "알 수 없는 아키텍처: $arch" }
  }
  Write-Host "== $arch ($target)"
  # The app links the Visual C++ runtime statically (tauri-build); the CLI does the same, so
  # neither needs the VC++ Redistributable on the user's PC.
  $savedFlags = $env:RUSTFLAGS
  $env:RUSTFLAGS = "$savedFlags -C target-feature=+crt-static".Trim()
  try { cargo build --release --locked -p cli --target $target } finally { $env:RUSTFLAGS = $savedFlags }
  $cli = Join-Path $Root "target/$target/release/agent-room.exe"
  if (-not (Test-Path $cli)) { throw "명령줄 도구가 만들어지지 않았습니다: $cli" }

  # Tauri wants the sidecar as <name>-<target triple>.exe; it installs it as agent-room.exe.
  $sidecarDir = Join-Path $Root 'app/src-tauri/target/sidecar'
  New-Item -ItemType Directory -Force -Path $sidecarDir | Out-Null
  Copy-Item -LiteralPath $cli -Destination (Join-Path $sidecarDir "agent-room-$target.exe") -Force

  Push-Location app
  try { npx tauri build --target $target --bundles nsis } finally { Pop-Location }

  $release = Join-Path $Root "app/src-tauri/target/$target/release"
  $appExe = Join-Path $release 'agent-room-app.exe'
  if (-not (Test-Path $appExe)) { throw "앱이 만들어지지 않았습니다: $appExe" }
  $setup = Get-ChildItem -LiteralPath (Join-Path $release 'bundle/nsis') -Filter "*_${Version}_*-setup.exe" |
    Select-Object -First 1
  if (-not $setup) { throw "설치 프로그램이 만들어지지 않았습니다: $release/bundle/nsis" }

  $base = "AgentRoom-$Version-windows-$arch"
  $setupOut = Join-Path $Dist "$base-setup.exe"
  $zipOut = Join-Path $Dist "$base.zip"
  Remove-Item -LiteralPath $setupOut, $zipOut -Force -ErrorAction SilentlyContinue
  Copy-Item -LiteralPath $setup.FullName -Destination $setupOut

  # The zip holds the two programs side by side, as the installer lays them out. Tauri links the
  # WebView2 loader statically; if a build ever ships WebView2Loader.dll, it goes in too.
  $stage = Join-Path ([IO.Path]::GetTempPath()) "agent-room-$([guid]::NewGuid().ToString('N'))"
  New-Item -ItemType Directory -Path $stage | Out-Null
  try {
    Copy-Item -LiteralPath $appExe -Destination $stage
    Copy-Item -LiteralPath $cli -Destination (Join-Path $stage 'agent-room.exe')
    $loader = Join-Path $release 'WebView2Loader.dll'
    if (Test-Path $loader) { Copy-Item -LiteralPath $loader -Destination $stage }
    Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zipOut
  } finally {
    Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
  }

  foreach ($f in @($zipOut, $setupOut)) {
    $hash = (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash.ToLowerInvariant()
    $name = Split-Path -Leaf $f
    [IO.File]::WriteAllText("$f.sha256", "$hash  $name`n")
  }
}

Write-Host '만든 파일:'
Get-ChildItem -LiteralPath $Dist -Filter "AgentRoom-$Version-windows-*" | ForEach-Object {
  Write-Host "  $($_.FullName) ($($_.Length) bytes)"
}
