$ErrorActionPreference = "Stop"

# Locate the official C++ workload and import its SDK/compiler environment only
# into this build process. cc-rs can find cl.exe without this, but the compiler
# may still be unable to load its own passes or select the Windows SDK.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (Test-Path -LiteralPath $vswhere -PathType Leaf) {
    $installation = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath |
        Select-Object -First 1
    $vsDevCmd = if ($installation) {
        Join-Path $installation "Common7\Tools\VsDevCmd.bat"
    }
    if ($vsDevCmd -and (Test-Path -LiteralPath $vsDevCmd -PathType Leaf)) {
        $variables = & cmd.exe /d /s /c "`"$vsDevCmd`" -arch=x64 -host_arch=x64 >nul && set"
        if ($LASTEXITCODE -ne 0) {
            throw "Visual Studio C++ environment initialization failed"
        }
        foreach ($line in $variables) {
            if ($line -match '^([^=]+)=(.*)$') {
                [Environment]::SetEnvironmentVariable($matches[1], $matches[2], "Process")
            }
        }
    }
}

# Keep compiler/test failures in the terminal without letting Windows open an
# interactive crash or critical-error dialog. Child processes inherit these
# flags. This is process-local and does not change Windows Error Reporting.
Add-Type -Namespace AnnwBuild -Name ErrorMode -MemberDefinition @"
[System.Runtime.InteropServices.DllImport("kernel32.dll")]
public static extern uint SetErrorMode(uint mode);
"@

$semFailCriticalErrors = [uint32]0x0001
$semNoGpFaultErrorBox = [uint32]0x0002
[void][AnnwBuild.ErrorMode]::SetErrorMode(
    $semFailCriticalErrors -bor $semNoGpFaultErrorBox
)

& cargo @args
exit $LASTEXITCODE
