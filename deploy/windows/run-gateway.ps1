#Requires -Version 5.1
<#
.SYNOPSIS
    Starts molcajete-gateway on Windows using a user-owned gateway.toml.

.DESCRIPTION
    Discovers gateway.toml automatically from -Config, $env:MOLCAJETE_CONFIG,
    <scriptDir>\config\gateway.toml (Scoop persist), <scriptDir>\gateway.toml,
    or %ProgramData%\molcajete\gateway.toml. Only explicitly passed script
    parameters override settings in the configuration file.
#>
[CmdletBinding()]
param(
    [string]$Config = "",
    [string]$Listen = "",
    [string]$DataDir = "",
    [string]$GuacdHost = "",
    [int]$GuacdPort = 0
)

$ErrorActionPreference = "Stop"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$exeCandidates = @(
    (Join-Path $scriptDir "molcajete-gateway.exe"),
    (Join-Path (Get-Location) "molcajete-gateway.exe")
)
$exe = $exeCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $exe) {
    $cmd = Get-Command molcajete-gateway.exe -ErrorAction SilentlyContinue
    if ($cmd) { $exe = $cmd.Source }
}
if (-not $exe) {
    throw "molcajete-gateway.exe was not found in the current directory or PATH."
}

$resolvedConfig = $null
if ($Config) {
    $resolvedConfig = $Config
} elseif ($env:MOLCAJETE_CONFIG) {
    $resolvedConfig = $env:MOLCAJETE_CONFIG
} else {
    $configCandidates = @(
        (Join-Path $scriptDir "config\gateway.toml"),
        (Join-Path $scriptDir "gateway.toml")
    )
    if ($env:ProgramData) {
        $configCandidates += (Join-Path $env:ProgramData "molcajete\gateway.toml")
    }
    $resolvedConfig = $configCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}

if ($PSBoundParameters.ContainsKey("Listen") -and $Listen) {
    $env:MOLCAJETE_LISTEN = $Listen
}
if ($PSBoundParameters.ContainsKey("DataDir") -and $DataDir) {
    $env:MOLCAJETE_DATA_DIR = $DataDir
}
if ($PSBoundParameters.ContainsKey("GuacdHost") -and $GuacdHost) {
    $env:MOLCAJETE_GUACD_HOST = $GuacdHost
}
if ($PSBoundParameters.ContainsKey("GuacdPort") -and $GuacdPort -gt 0) {
    $env:MOLCAJETE_GUACD_PORT = "$GuacdPort"
}

if ($resolvedConfig) {
    Write-Host "Starting molcajete-gateway with config $resolvedConfig..."
    & $exe --config $resolvedConfig
} else {
    Write-Host "Starting molcajete-gateway with built-in defaults..."
    & $exe
}
