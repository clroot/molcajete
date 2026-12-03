#Requires -Version 5.1
<#
.SYNOPSIS
    Starts molcajeted on Windows loopback for native GPU video encoding (NVENC, QSV, AMF).

.DESCRIPTION
    Run from an extracted release archive directory (or when molcajeted.exe is in PATH).
    The Guacamole protocol has no authentication, so bind to 127.0.0.1 by default.
#>
[CmdletBinding()]
param(
    [string]$BindHost = "127.0.0.1",
    [int]$BindPort = 4822,
    [string]$Video = "h265,h264,av1",
    [string]$FfmpegPath = ""
)

$ErrorActionPreference = "Stop"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$exeCandidates = @(
    (Join-Path $scriptDir "molcajeted.exe"),
    (Join-Path (Get-Location) "molcajeted.exe")
)
$exe = $exeCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $exe) {
    $cmd = Get-Command molcajeted.exe -ErrorAction SilentlyContinue
    if ($cmd) { $exe = $cmd.Source }
}
if (-not $exe) {
    throw "molcajeted.exe was not found in the current directory or PATH."
}

if ($FfmpegPath) {
    $env:MOLCAJETED_FFMPEG = $FfmpegPath
} elseif (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
    Write-Warning "ffmpeg was not found in PATH; video mode will be disabled unless MOLCAJETED_FFMPEG is set."
}

$env:MOLCAJETED_BIND_HOST = $BindHost
$env:MOLCAJETED_BIND_PORT = "$BindPort"
$env:MOLCAJETED_VIDEO = $Video

Write-Host "Starting molcajeted on ${BindHost}:${BindPort} (video=${Video})..."
& $exe
