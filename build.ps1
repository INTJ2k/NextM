# Builds the whole of NextM into out\NextM.   .\build.ps1 [-SkipEngine]
# Needs Rust, Node 24 or newer and the C++ build tools of Visual Studio.
param([switch]$SkipEngine)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot; $out = "$root\out\NextM"; $pack = "$root\launcher\src-tauri\pack\engine"
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
# Keeps this PC's folders and user name out of the programs.
$env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$root=nextm", "--remap-path-prefix=$env:USERPROFILE=home") -join [string][char]0x1f
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }
$env:CARGO_TARGET_DIR = $target
function Invoke-In([string]$dir, [string]$what) {
  Push-Location $dir
  try { cmd /c "$what 2>&1"; if ($LASTEXITCODE) { throw "failed: $what" } } finally { Pop-Location }
}
if (-not $SkipEngine) {
  # The menus' helper and free roam go inside sixm.dll, so they come first.
  Invoke-In "$root\engine" 'cargo build --release --locked -p sixm-nui-host -p larp-freemode'
  $env:SIXM_NUI_HOST_EXE = "$target\release\sixm-nui-host.exe"; $env:SIXM_FREEMODE_DLL = "$target\release\larp_freemode.dll"
  Invoke-In "$root\engine" 'cargo build --release --locked -p sixm -p sixm-host -p sixm-server'
}
# The C parts keep the path of your home folder in their messages: out of there.
Invoke-In $root "node tools\scrub.mjs `"$target\release\sixm.dll`" `"$target\release\sixm_host.dll`" `"$target\release\sixm-server.exe`""
New-Item -ItemType Directory "$pack\mods", "$pack\licenses\NextM-engine", "$out\server\start" -Force | Out-Null
Copy-Item "$target\release\sixm.dll", "$target\release\sixm_host.dll" "$pack\mods" -Force
Copy-Item "$root\engine\LICENSE", "$root\engine\NOTICE.md" "$pack\licenses\NextM-engine" -Force
# The launcher, with the engine inside it.
Invoke-In "$root\launcher" 'npm ci'
Invoke-In "$root\launcher" 'npx tauri build --no-bundle'
# The server program for a PC or a VPS of its own.
Invoke-In "$root\server" 'cargo build --release --locked'
# The finished folder.
Copy-Item "$target\release\nextm.exe" "$out\NextM.exe" -Force
Copy-Item "$target\release\nextm-server.exe" "$root\out\NextM-Server.exe" -Force
Copy-Item "$root\launcher\extra\*", "$root\server\pack\START HERE.txt", "$root\LICENSE", "$root\NOTICE" $out -Force
Copy-Item "$target\release\sixm-server.exe" "$out\server\nextm-engine.exe" -Force
Copy-Item "$root\server\host\server.default.toml", "$root\scripts\LICENSE", "$root\scripts\LICENSE.GPL", "$root\scripts\NOTICE.md" "$out\server" -Force
Copy-Item "$root\scripts\resources" "$out\server" -Recurse -Force
Invoke-In $root "node server\host\make-start.mjs `"$out\server\start\nextm_core.db`""
"ready: $out"
