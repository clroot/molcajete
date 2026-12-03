#Requires -Version 5.1
<#
.SYNOPSIS
    Starts molcajeted on Windows for native GPU video encoding (NVENC, QSV, AMF).

.DESCRIPTION
    Discovers molcajeted.toml automatically from -Config, $env:MOLCAJETED_CONFIG,
    <scriptDir>\config\molcajeted.toml (Scoop persist), <scriptDir>\molcajeted.toml,
    or %ProgramData%\molcajete\molcajeted.toml. Only explicitly passed script
    parameters override settings in the configuration file.
#>
[CmdletBinding()]
param(
    [string]$Config = "",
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

$resolvedConfig = $null
if ($Config) {
    $resolvedConfig = $Config
} elseif ($env:MOLCAJETED_CONFIG) {
    $resolvedConfig = $env:MOLCAJETED_CONFIG
} else {
    $configCandidates = @(
        (Join-Path $scriptDir "config\molcajeted.toml"),
        (Join-Path $scriptDir "molcajeted.toml")
    )
    if ($env:ProgramData) {
        $configCandidates += (Join-Path $env:ProgramData "molcajete\molcajeted.toml")
    }
    $resolvedConfig = $configCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}

if ($PSBoundParameters.ContainsKey("FfmpegPath") -and $FfmpegPath) {
    $env:MOLCAJETED_FFMPEG = $FfmpegPath
} elseif (-not $env:MOLCAJETED_FFMPEG -and -not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
    Write-Warning "ffmpeg was not found in PATH; video mode will be disabled unless configured in molcajeted.toml or MOLCAJETED_FFMPEG."
}

if ($PSBoundParameters.ContainsKey("BindHost")) {
    $env:MOLCAJETED_BIND_HOST = $BindHost
} elseif (-not $resolvedConfig -and -not $env:MOLCAJETED_BIND_HOST) {
    $env:MOLCAJETED_BIND_HOST = $BindHost
}

if ($PSBoundParameters.ContainsKey("BindPort")) {
    $env:MOLCAJETED_BIND_PORT = "$BindPort"
} elseif (-not $resolvedConfig -and -not $env:MOLCAJETED_BIND_PORT) {
    $env:MOLCAJETED_BIND_PORT = "$BindPort"
}

if ($PSBoundParameters.ContainsKey("Video")) {
    $env:MOLCAJETED_VIDEO = $Video
} elseif (-not $resolvedConfig -and -not $env:MOLCAJETED_VIDEO) {
    $env:MOLCAJETED_VIDEO = $Video
}

if ($resolvedConfig) {
    Write-Host "Starting molcajeted with config $resolvedConfig..."
    & $exe --config $resolvedConfig
} else {
    Write-Host "Starting molcajeted on ${BindHost}:${BindPort} (video=${Video})..."
    & $exe
}
