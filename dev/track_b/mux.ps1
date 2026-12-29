#requires -Version 7.0
<#
.SYNOPSIS
Build the stable MUX launcher or run a focused set of launcher tests.
.EXAMPLE
& .\dev\track_b\mux.ps1 -Launcher
.EXAMPLE
& .\dev\track_b\mux.ps1 -Filter 'test(settings_calendar_)'
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory, ParameterSetName='Launcher')][switch]$Launcher,
    [Parameter(Mandatory, ParameterSetName='Tests')][ValidateNotNullOrEmpty()][string]$Filter,
    [Parameter(ParameterSetName='Tests')][switch]$IncludeLibrary,
    [Parameter(ParameterSetName='Tests')][switch]$LibraryOnly
)

$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'The MUX build preset requires Windows.' }
if ($IncludeLibrary -and $LibraryOnly) { throw 'Choose one library selection.' }
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$cargo = (Get-Command cargo.exe -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
$previousDebug = $env:CARGO_PROFILE_FAST_DEV_DEBUG
Push-Location -LiteralPath $root
try {
    if ($PSCmdlet.ParameterSetName -eq 'Launcher') {
        . (Join-Path $PSScriptRoot 'linker_mode.ps1')
        Assert-NoConflictingBundledLldConfiguration -RepositoryRoot $root -CargoExecutable $cargo
        $lld = Resolve-ActiveSysrootBundledLld -RepositoryRoot $root
        # Only the launcher receives these flags. Global rustflags invalidate dependencies.
        $arguments = @('rustc', '--locked', '--profile', 'fast-dev', '--bin', 'multi_launcher',
            '--message-format=json-render-diagnostics',
            '-j', '6', '--', "-Clinker=$lld", '-Clinker-flavor=lld-link')
    } else {
        $arguments = @('nextest', 'run', '--locked', '--cargo-profile', 'fast-dev',
            '--build-jobs', '6', '-p', 'multi_launcher', '--no-fail-fast')
        if (!$LibraryOnly) { $arguments += @('--bin', 'multi_launcher') }
        if ($IncludeLibrary -or $LibraryOnly) { $arguments += '--lib' }
        $arguments += @('-E', $Filter)
    }
    $env:CARGO_PROFILE_FAST_DEV_DEBUG = '0'
    if ($PSCmdlet.ParameterSetName -eq 'Launcher') {
        # An explicit Cargo target or target-dir can leave an old executable at the stable path.
        $expected = Join-Path $root 'target\fast-dev\multi_launcher.exe'
        $emitted = $null
        & $cargo @arguments | ForEach-Object {
            if ($_ -match '"compiler-artifact"' -and $_ -match 'multi_launcher\.exe') {
                $artifact = $_ | ConvertFrom-Json
                if ($artifact.target.name -eq 'multi_launcher' -and $artifact.executable) {
                    $emitted = $artifact.executable
                }
            }
        }
        $code = $LASTEXITCODE
        if ($code -eq 0 -and ($emitted -ne $expected -or !(Test-Path -LiteralPath $expected -PathType Leaf))) {
            throw "Cargo reported '$emitted' instead of the stable launcher '$expected'. Check target overrides."
        }
    } else {
        & $cargo @arguments
        $code = $LASTEXITCODE
    }
} finally {
    $env:CARGO_PROFILE_FAST_DEV_DEBUG = $previousDebug
    Pop-Location
}
exit $code
