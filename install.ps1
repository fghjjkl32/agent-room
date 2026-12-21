<#
Agent Room installer for Windows (Windows PowerShell 5.1 and PowerShell 7).

  irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1 | iex
  & ([scriptblock]::Create((irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1))) -Version v0.2.0
  & ([scriptblock]::Create((irm https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.ps1))) -Uninstall

Installs agent-room-app.exe and the agent-room.exe command into %LOCALAPPDATA%\Programs\Agent Room
(replacing an older copy after quitting it), adds that folder to the user PATH, creates a Start
menu shortcut and starts the app. Running it again updates to the latest release.

For testing without a release:
  AGENT_ROOM_ZIP_URL       zip to install instead of the GitHub release (https://, file:// or a path)
  AGENT_ROOM_APP_DIR       install folder (default %LOCALAPPDATA%\Programs\Agent Room)
  AGENT_ROOM_NO_OPEN=1     do not start the app at the end

The file is UTF-8 without a byte order mark: `irm | iex` gets it as text either way, but a BOM
would reach iex as a character the PowerShell parser does not skip. Windows PowerShell 5.1 reads
a saved copy without a BOM in the ANSI code page, so run a saved copy with pwsh or through iex.
Everything runs inside a function so `iex` does not change the caller's session preferences.
#>
param(
  [string]$Version = '',
  [switch]$Uninstall
)

function Install-AgentRoom {
  param([string]$Version, [bool]$Uninstall)

  $ErrorActionPreference = 'Stop'
  $ProgressPreference = 'SilentlyContinue'
  try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
  } catch {}

  if ($env:OS -ne 'Windows_NT') { throw 'install.ps1 은 Windows 전용입니다. macOS 에서는 install.sh 를 써 주세요.' }

  $Repo = 'fghjjkl32/agent-room'
  $Url = "https://raw.githubusercontent.com/$Repo/main/install.ps1"
  if ($env:AGENT_ROOM_APP_DIR) { $AppDir = $env:AGENT_ROOM_APP_DIR } else { $AppDir = Join-Path $env:LOCALAPPDATA 'Programs\Agent Room' }
  $AppDir = [IO.Path]::GetFullPath($AppDir).TrimEnd('\')
  $AppExe = Join-Path $AppDir 'agent-room-app.exe'
  $Shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Agent Room.lnk'
  # AGENT_ROOM_APP_DIR may name a folder of the user's own: only a folder holding the app is replaced or removed.
  if ((Test-Path -LiteralPath $AppDir) -and -not (Test-Path -LiteralPath $AppExe)) {
    throw "$AppDir 에 agent-room-app.exe 가 없어 Agent Room 설치 폴더가 아닌 것으로 보고 건드리지 않았습니다. AGENT_ROOM_APP_DIR 을 확인해 주세요."
  }

  # Only the app started from $AppDir (never another copy). An `agent-room serve` started from the
  # command line is the user's own process; it keeps the old agent-room.exe open (see Move-Item below).
  function Get-InstalledApp {
    $prefix = $AppDir + '\'
    Get-Process -Name 'agent-room-app' -ErrorAction SilentlyContinue | Where-Object {
      $p = $null
      try { $p = $_.Path } catch {}
      $p -and $p.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)
    }
  }

  function Stop-InstalledApp {
    $running = @(Get-InstalledApp)
    if ($running.Count -eq 0) { return }
    Write-Host '실행 중인 Agent Room 을 종료합니다. (방장인 방이 있으면 앱이 종료를 확인합니다.)'
    foreach ($p in $running) { try { [void]$p.CloseMainWindow() } catch {} }
    for ($i = 0; $i -lt 30; $i++) {
      if (@(Get-InstalledApp).Count -eq 0) { return }
      Start-Sleep -Seconds 1
    }
    throw "Agent Room 이 종료되지 않았습니다. 작업 표시줄 오른쪽 알림 영역의 Agent Room 아이콘에서 '완전히 종료' 를 누른 뒤 다시 실행해 주세요."
  }

  # The user PATH is read and written in the registry as is, so entries like %USERPROFILE%\bin stay
  # unexpanded ([Environment]::SetEnvironmentVariable would expand them).
  function Get-UserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
    if (-not $key) { return '' }
    try { return [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames) } finally { $key.Close() }
  }

  function Set-UserPath([string]$Value) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    try { $key.SetValue('Path', $Value, [Microsoft.Win32.RegistryValueKind]::ExpandString) } finally { $key.Close() }
    # Tell Explorer, so terminals opened from now on see the new PATH.
    if (-not ('AgentRoomInstall.Native' -as [type])) {
      Add-Type -Namespace AgentRoomInstall -Name Native -MemberDefinition @'
[DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
public static extern IntPtr SendMessageTimeout(IntPtr hWnd, uint Msg, UIntPtr wParam, string lParam, uint fuFlags, uint uTimeout, out UIntPtr lpdwResult);
'@
    }
    $result = [UIntPtr]::Zero
    [void][AgentRoomInstall.Native]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [UIntPtr]::Zero, 'Environment', 2, 5000, [ref]$result)
  }

  function Test-SameDir([string]$A, [string]$B) {
    $a1 = [Environment]::ExpandEnvironmentVariables($A.Trim()).TrimEnd('\')
    return $a1 -ieq $B
  }

  function Remove-Shortcut {
    if (-not (Test-Path -LiteralPath $Shortcut)) { return }
    # Only the shortcut this installer made (setup.exe makes one with the same name for its copy).
    $target = ''
    try { $target = (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut).TargetPath } catch {}
    if ($target -and $target -ieq $AppExe) { Remove-Item -LiteralPath $Shortcut -Force }
  }

  if ($Uninstall) {
    Stop-InstalledApp
    if (Test-Path -LiteralPath $AppDir) {
      try {
        Remove-Item -LiteralPath $AppDir -Recurse -Force
      } catch {
        throw "$AppDir 를 지우지 못했습니다. 터미널에서 실행 중인 agent-room 명령(serve 등)을 닫은 뒤 다시 실행해 주세요."
      }
    }
    $userPath = Get-UserPath
    $kept = @($userPath -split ';' | Where-Object { $_ -and -not (Test-SameDir $_ $AppDir) })
    if ($kept.Count -ne @($userPath -split ';' | Where-Object { $_ }).Count) { Set-UserPath ($kept -join ';') }
    Remove-Shortcut
    Write-Host 'Agent Room 을 지웠습니다.'
    Write-Host '남아 있는 것:'
    Write-Host '  - 저장 폴더 %USERPROFILE%\.agent-room (방, 설정, 토큰). 지우려면: Remove-Item -Recurse -Force "$env:USERPROFILE\.agent-room"'
    Write-Host '  - AI 도구의 MCP 등록. 지우려면: claude mcp remove agent-room -s user / gemini mcp remove -s user agent-room'
    Write-Host '    Codex 는 %USERPROFILE%\.codex\config.toml 의 [mcp_servers.agent-room] 부분을 지웁니다.'
    return
  }

  $cpu = $env:PROCESSOR_ARCHITEW6432
  if (-not $cpu) { $cpu = $env:PROCESSOR_ARCHITECTURE }
  switch ($cpu) {
    'AMD64' { $Arch = 'x64' }
    'ARM64' { $Arch = 'arm64' }
    default { throw "지원하지 않는 CPU 입니다: $cpu" }
  }

  $Tmp = Join-Path ([IO.Path]::GetTempPath()) ('agent-room-install-' + [guid]::NewGuid().ToString('N'))
  New-Item -ItemType Directory -Path $Tmp | Out-Null
  try {
    function Get-Download([string]$From, [string]$To) {
      if ($From -match '^https?://') {
        Invoke-WebRequest -Uri $From -OutFile $To -UseBasicParsing
      } else {
        $local = $From
        if ($local -like 'file://*') { $local = ([Uri]$local).LocalPath }
        Copy-Item -LiteralPath $local -Destination $To
      }
    }

    if ($env:AGENT_ROOM_ZIP_URL) {
      $ZipUrl = $env:AGENT_ROOM_ZIP_URL
      $Tag = '(직접 지정)'
    } else {
      if (-not $Version) {
        Write-Host '최신 릴리스를 확인합니다…'
        try {
          $Version = (Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -UseBasicParsing).tag_name
        } catch {
          throw 'GitHub 에서 최신 릴리스를 찾지 못했습니다. 인터넷 연결을 확인하거나 -Version 으로 버전을 적어 주세요.'
        }
        if (-not $Version) { throw '최신 릴리스의 버전을 읽지 못했습니다.' }
      }
      if ($Version -like 'v*') { $Tag = $Version } else { $Tag = "v$Version" }
      $base = "https://github.com/$Repo/releases/download/$Tag/AgentRoom-$($Tag.Substring(1))-windows"
      $ZipUrl = "$base-$Arch.zip"
      if ($Arch -eq 'arm64') {
        # No arm64 build in this release: the x64 build runs under emulation.
        try { Invoke-WebRequest -Uri $ZipUrl -Method Head -UseBasicParsing | Out-Null } catch {
          Write-Host '이 릴리스에는 ARM64 용 파일이 없어 x64 용을 설치합니다. (에뮬레이션으로 실행됩니다.)'
          $Arch = 'x64'
          $ZipUrl = "$base-x64.zip"
        }
      }
    }

    Write-Host "Agent Room $Tag ($Arch) 을 내려받습니다…"
    $zip = Join-Path $Tmp 'app.zip'
    try { Get-Download $ZipUrl $zip } catch { throw "내려받지 못했습니다: $ZipUrl" }

    # Check the published checksum when there is one (releases always have it).
    $sha = Join-Path $Tmp 'app.zip.sha256'
    $haveSha = $true
    try { Get-Download "$ZipUrl.sha256" $sha } catch { $haveSha = $false }
    if ($haveSha) {
      $want = (([IO.File]::ReadAllText($sha)).Trim() -split '\s+')[0]
      $got = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
      if ($want -ine $got) { throw '내려받은 파일의 체크섬이 맞지 않습니다. 다시 시도해 주세요.' }
    } elseif (-not $env:AGENT_ROOM_ZIP_URL) {
      throw "체크섬 파일($ZipUrl.sha256)을 내려받지 못했습니다."
    }

    $unpacked = Join-Path $Tmp 'unpacked'
    Expand-Archive -LiteralPath $zip -DestinationPath $unpacked -Force
    if (-not (Test-Path -LiteralPath (Join-Path $unpacked 'agent-room-app.exe'))) {
      throw '내려받은 파일에 agent-room-app.exe 가 없습니다.'
    }

    # Copy next to the old folder first, so a failed copy never leaves the user without an app.
    $parent = Split-Path -Parent $AppDir
    New-Item -ItemType Directory -Force -Path $parent | Out-Null
    $new = "$AppDir.new"
    $old = "$AppDir.old"
    if (Test-Path -LiteralPath $new) { Remove-Item -LiteralPath $new -Recurse -Force }
    try {
      New-Item -ItemType Directory -Path $new | Out-Null
      Copy-Item -Path (Join-Path $unpacked '*') -Destination $new -Recurse -Force
      # Files from the internet carry Mark-of-the-Web; clear it so Windows does not ask on every start.
      Get-ChildItem -LiteralPath $new -Recurse -File | Unblock-File
    } catch {
      Remove-Item -LiteralPath $new -Recurse -Force -ErrorAction SilentlyContinue
      throw "앱을 $parent 에 복사하지 못했습니다."
    }

    Stop-InstalledApp
    if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Recurse -Force -ErrorAction SilentlyContinue }
    if (Test-Path -LiteralPath $AppDir) {
      try {
        Move-Item -LiteralPath $AppDir -Destination $old
      } catch {
        Remove-Item -LiteralPath $new -Recurse -Force -ErrorAction SilentlyContinue
        throw "$AppDir 의 파일을 쓰고 있는 프로그램이 있습니다. 터미널에서 실행 중인 agent-room 명령(serve 등)을 닫은 뒤 다시 실행해 주세요."
      }
    }
    Move-Item -LiteralPath $new -Destination $AppDir
    if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Recurse -Force -ErrorAction SilentlyContinue }
    Write-Host "앱을 설치했습니다: $AppDir"

    $userPath = Get-UserPath
    $entries = @($userPath -split ';' | Where-Object { $_ })
    if (-not ($entries | Where-Object { Test-SameDir $_ $AppDir })) {
      Set-UserPath ((@($entries) + $AppDir) -join ';')
      Write-Host "명령줄 도구 agent-room 을 사용자 PATH 에 더했습니다: $AppDir"
    }
    if (-not (@($env:Path -split ';') | Where-Object { $_ -and (Test-SameDir $_ $AppDir) })) {
      $env:Path = $env:Path.TrimEnd(';') + ';' + $AppDir
    }

    try {
      $lnk = (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut)
      $lnk.TargetPath = $AppExe
      $lnk.WorkingDirectory = $AppDir
      $lnk.Save()
    } catch {
      Write-Host "주의: 시작 메뉴 바로 가기를 만들지 못했습니다. 앱은 $AppExe 입니다."
    }

    $setupCopy = Join-Path $env:LOCALAPPDATA 'Agent Room\agent-room-app.exe'
    if ((Test-Path -LiteralPath $setupCopy) -and -not ($setupCopy -ieq $AppExe)) {
      Write-Host ''
      Write-Host '주의: 설치 프로그램(setup.exe)으로 설치한 Agent Room 이 %LOCALAPPDATA%\Agent Room 에도 있습니다.'
      Write-Host '  하나만 쓰려면 설정 → 앱 → 설치된 앱 에서 그쪽 Agent Room 을 제거해 주세요.'
    }
  } finally {
    Remove-Item -LiteralPath $Tmp -Recurse -Force -ErrorAction SilentlyContinue
  }

  Write-Host ''
  Write-Host "다 됐습니다. 앱이 열리면 소개와 'AI 연결하기' 안내를 따라 주세요."
  Write-Host '새로 여는 터미널에서 agent-room 명령을 쓸 수 있습니다.'
  Write-Host "지우려면: & ([scriptblock]::Create((irm $Url))) -Uninstall"
  if ($env:AGENT_ROOM_NO_OPEN -ne '1') {
    Start-Process -FilePath $AppExe -WorkingDirectory $AppDir
  }
}

try {
  Install-AgentRoom -Version $Version -Uninstall $Uninstall.IsPresent
} catch {
  Write-Host ('오류: ' + $_.Exception.Message) -ForegroundColor Red
  # Run as a file (CI, a saved copy): fail the process. Through iex: keep the user's window open.
  if ($MyInvocation.MyCommand.Path) { exit 1 }
}
