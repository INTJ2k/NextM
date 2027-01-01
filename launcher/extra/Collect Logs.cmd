@echo off
rem Puts this computer's NextM logs in one zip on the desktop. Sends nothing anywhere.
rem Internet addresses and account ids are blanked out before they are written.
title NextM logs
powershell -NoProfile -ExecutionPolicy Bypass -Command "$t=[IO.File]::ReadAllText('%~f0'); & ([scriptblock]::Create($t.Substring($t.LastIndexOf('#PS#')+4)))"
pause
exit /b
#PS#
$ErrorActionPreference = 'SilentlyContinue'
$game = "$env:LOCALAPPDATA\NextM\Client\data"
$files = @(
  "$game\game\mods\sixm-host.log", "$game\game\mods\sixm-host-prev.log", "$game\game\logs\sixm-host.log",
  "$game\game\logs\launcher.log", "$game\nextm.log",
  "$env:LOCALAPPDATA\larp\logs\sixm-host.log", "$env:LOCALAPPDATA\larp\logs\sixm-spawn.log", "$env:LOCALAPPDATA\larp\logs\sixm-spawn-prev.log"
) | Where-Object { Test-Path -LiteralPath $_ }
if (-not $files) { 'No logs found. Play once with NextM first.'; return }
$work = Join-Path $env:TEMP ('nextm-logs-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory $work | Out-Null
$n = 0
foreach ($f in $files) {
  $n++
  # The game may still hold the file, and one log can be long: the last 12 MB are plenty.
  $s = New-Object IO.FileStream($f, 'Open', 'Read', 'ReadWrite, Delete')
  $max = 12MB
  if ($s.Length -gt $max) { [void]$s.Seek(-$max, 'End') }
  $r = New-Object IO.StreamReader($s, [Text.Encoding]::UTF8)
  $text = $r.ReadToEnd(); $r.Close()
  $text = $text -replace '\b\d{1,3}(\.\d{1,3}){3}\b', '<ip>'
  $text = $text -replace '(?i)\[[0-9a-f:]*::?[0-9a-f:]+\](?=:\d)', '<ip>'
  $text = $text -replace '(?i)\b(license|licence|fluxer|discord|steam):[0-9a-z]+', '$1:<id>'
  $text = $text -replace [regex]::Escape($env:USERNAME), '<user>'
  [IO.File]::WriteAllText((Join-Path $work ("$n-" + [IO.Path]::GetFileName($f))), $text)
  'took ' + [IO.Path]::GetFileName($f)
}
$zip = Join-Path ([Environment]::GetFolderPath('Desktop')) ('NextM logs ' + (Get-Date -Format 'yyyy-MM-dd HH-mm') + '.zip')
Add-Type -AssemblyName System.IO.Compression.FileSystem
if (Test-Path -LiteralPath $zip) { $zip = $zip -replace '\.zip$', (' ' + (Get-Random -Maximum 999) + '.zip') }
[IO.Compression.ZipFile]::CreateFromDirectory($work, $zip)
Remove-Item -LiteralPath $work -Recurse -Force
''
'Done. The file is on your desktop:'
[IO.Path]::GetFileName($zip)
