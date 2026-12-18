#requires -Version 5.1
<#
.SYNOPSIS
    Command-line build for the UberDisplay USB filter driver (KMDF), x64 + ARM64.

.DESCRIPTION
    This script does NOT rely on the Visual Studio WDK project integration
    (which is not installed on the dev box it was written for). It drives
    cl.exe / link.exe directly against the standalone WDK headers and libs, so
    it works from a plain "VS Build Tools + standalone WDK" install.

    It auto-detects the WDK (Windows Kits 10) and the MSVC toolset. For each
    requested architecture it compiles the driver, links a .sys, then runs the
    static checks that need no install (stampinf, infverif). It NEVER installs,
    signs with a real cert, loads, or touches any device.

    ARM64 is only attempted if the MSVC ARM64 cross compiler
    (VC\Tools\MSVC\<ver>\bin\Hostx64\arm64\cl.exe) is present. If it is missing
    the script reports exactly that and continues with the other architectures.

.PARAMETER Arch
    Architectures to build: x64, arm64, or both (default).

.PARAMETER SkipChecks
    Skip the stampinf/infverif static checks.
#>
[CmdletBinding()]
param(
    [ValidateSet('x64','arm64','both')]
    [string]$Arch = 'both',
    [switch]$SkipChecks
)

$ErrorActionPreference = 'Stop'
$root    = Split-Path -Parent $PSScriptRoot
$srcDir  = Join-Path $root 'driver'
$incDir  = Join-Path $root 'include'
$outRoot = Join-Path $root 'out'
$kmdfVer = '1.33'

function Fail($msg) { Write-Host "ERROR: $msg" -ForegroundColor Red; exit 2 }
function Info($msg) { Write-Host $msg -ForegroundColor Cyan }

# --- Locate the WDK (Windows Kits 10) ------------------------------------
$kitRoot = 'C:\Program Files (x86)\Windows Kits\10'
if (-not (Test-Path $kitRoot)) { Fail "Windows Kit not found at $kitRoot" }
$kitVer = (Get-ChildItem (Join-Path $kitRoot 'Lib') -Directory |
           Where-Object { Test-Path (Join-Path $_.FullName 'km') } |
           Sort-Object Name -Descending | Select-Object -First 1).Name
if (-not $kitVer) { Fail "No WDK km libraries found under $kitRoot\Lib" }
Info "WDK version: $kitVer"

$incKm     = Join-Path $kitRoot "Include\$kitVer\km"
$incShared = Join-Path $kitRoot "Include\$kitVer\shared"
$incWdf    = Join-Path $kitRoot "Include\wdf\kmdf\$kmdfVer"
$toolsVer  = $kitVer

# --- Locate MSVC via vswhere ---------------------------------------------
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) { Fail "vswhere.exe not found" }
$vcReq = 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64'
$vsPath = & $vswhere -latest -prerelease -products * -requires $vcReq -property installationPath | Select-Object -First 1
if (-not $vsPath) {
    # Fall back: scan all installs for one that actually has a VC toolset.
    $vsPath = & $vswhere -all -prerelease -products * -property installationPath |
              Where-Object { Test-Path (Join-Path $_ 'VC\Tools\MSVC') } |
              Select-Object -First 1
}
if (-not $vsPath) { Fail "No Visual Studio with C++ toolset found" }
$msvcBase = Join-Path $vsPath 'VC\Tools\MSVC'
$msvcVer  = (Get-ChildItem $msvcBase -Directory | Sort-Object Name -Descending | Select-Object -First 1).Name
$msvcRoot = Join-Path $msvcBase $msvcVer
Info "MSVC: $msvcRoot"

$archList = if ($Arch -eq 'both') { @('x64','arm64') } else { @($Arch) }

$results = @()

foreach ($a in $archList) {
    Write-Host ""
    Info "==================== $a ===================="

    switch ($a) {
        'x64'   { $clDir = Join-Path $msvcRoot 'bin\Hostx64\x64';   $machine='X64';   $archDef=@('_AMD64_','AMD64'); $libArch='x64';   $stampArch='amd64' }
        'arm64' { $clDir = Join-Path $msvcRoot 'bin\Hostx64\arm64'; $machine='ARM64'; $archDef=@('_ARM64_','ARM64'); $libArch='arm64'; $stampArch='arm64' }
    }

    $cl   = Join-Path $clDir 'cl.exe'
    $link = Join-Path $clDir 'link.exe'
    if (-not (Test-Path $cl)) {
        $msg = "MSVC $a cross compiler not installed (missing $cl). " +
               "Install the VS component 'MSVC v143 - VS 2022 C++ ARM64 build tools' " +
               "(or the matching ARM64 Spectre libs) to enable this architecture."
        Write-Host "SKIP $a : $msg" -ForegroundColor Yellow
        $results += [pscustomobject]@{ Arch=$a; Status='SKIPPED'; Detail=$msg }
        continue
    }

    $libKm  = Join-Path $kitRoot "Lib\$kitVer\km\$libArch"
    $libWdf = Join-Path $kitRoot "Lib\wdf\kmdf\$libArch\$kmdfVer"
    foreach ($p in @($libKm,$libWdf)) { if (-not (Test-Path $p)) { Fail "Missing lib dir: $p" } }

    $outDir = Join-Path $outRoot $a
    New-Item -ItemType Directory -Force $outDir | Out-Null

    # Put the host toolset bin on PATH so cl/link find their own DLLs.
    $env:PATH = "$clDir;" + $env:PATH

    $incMsvc = Join-Path $msvcRoot 'include'
    $incs = @($incDir,$srcDir,$incMsvc,
              (Join-Path $kitRoot "Include\$kitVer\ucrt"),
              $incKm,$incShared,$incWdf,
              (Join-Path $kitRoot "Include\$kitVer\km\crt")) |
            Where-Object { Test-Path $_ } | ForEach-Object { "/I$_" }

    $defs = @('WIN32_LEAN_AND_MEAN=1','POOL_NX_OPTIN=1',
              'KMDF_VERSION_MAJOR=1','KMDF_VERSION_MINOR=33',
              'DEPRECATE_DDK_FUNCTIONS=1','NDEBUG') + $archDef |
            ForEach-Object { "/D$_" }

    # Kernel-mode compile flags (close to what the WDK MSBuild targets pass).
    $cflags = @('/c','/nologo','/W4','/WX-','/Od','/Oy-','/GF','/Gm-','/GS','/Gy',
                '/fp:precise','/Zc:wchar_t-','/Zc:forScope','/Zc:inline','/GR-',
                '/kernel','/Zl','/FC')

    $srcFiles = @('driver.c','device.c','aoa.c','control.c','registry.c') |
                ForEach-Object { Join-Path $srcDir $_ }

    $objs = @()
    $compileOk = $true
    foreach ($s in $srcFiles) {
        $obj = Join-Path $outDir ([IO.Path]::GetFileNameWithoutExtension($s) + '.obj')
        $objs += $obj
        $args = $cflags + $incs + $defs + @("/Fo$obj", "$s")
        Write-Host "cl  $([IO.Path]::GetFileName($s))"
        & $cl @args
        if ($LASTEXITCODE -ne 0) { $compileOk = $false; break }
    }
    if (-not $compileOk) {
        $results += [pscustomobject]@{ Arch=$a; Status='COMPILE FAILED'; Detail='see cl output above' }
        continue
    }

    # Compile the version resource.
    $rc = Join-Path $srcDir 'uberdisplay_usbflt.rc'
    $res = Join-Path $outDir 'uberdisplay_usbflt.res'
    $rcExe = Join-Path $kitRoot "bin\$toolsVer\x64\rc.exe"
    if (Test-Path $rcExe) {
        $rcIncs = @((Join-Path $kitRoot "Include\$kitVer\um"),$incShared,$incMsvc) |
                  Where-Object { Test-Path $_ } | ForEach-Object { "/I$_" }
        & $rcExe /nologo /fo "$res" @rcIncs "$rc"
        if ($LASTEXITCODE -ne 0) { Write-Host "rc failed (non-fatal); linking without version resource" -ForegroundColor Yellow; $res = $null }
    } else { $res = $null }

    # Link the driver.
    $outSys = Join-Path $outDir 'uberdisplay_usbflt.sys'
    $libs = @(
        (Join-Path $libKm  'ntoskrnl.lib'),
        (Join-Path $libKm  'hal.lib'),
        (Join-Path $libKm  'BufferOverflowFastFailK.lib'),
        (Join-Path $libKm  'ntstrsafe.lib'),
        (Join-Path $libKm  'wdmsec.lib'),
        (Join-Path $libWdf 'wdfdriverentry.lib'),
        (Join-Path $libWdf 'WdfLdr.lib')
    )

    $pdb = [IO.Path]::ChangeExtension($outSys,'pdb')
    $lflags = @('/NOLOGO',"/OUT:$outSys","/MACHINE:$machine",'/DRIVER',
                '/SUBSYSTEM:NATIVE','/ENTRY:FxDriverEntry','/NODEFAULTLIB',
                '/OPT:REF','/OPT:ICF','/INCREMENTAL:NO',"/PDB:$pdb",'/DEBUG')
    $linkArgs = $lflags + $objs
    if ($res) { $linkArgs += $res }
    $linkArgs += $libs

    Write-Host "link uberdisplay_usbflt.sys"
    & $link @linkArgs
    if ($LASTEXITCODE -ne 0) {
        $results += [pscustomobject]@{ Arch=$a; Status='LINK FAILED'; Detail='see link output above' }
        continue
    }

    $size = (Get-Item $outSys).Length
    Info "Built $outSys ($size bytes)"
    $results += [pscustomobject]@{ Arch=$a; Status='BUILT'; Detail="$outSys ($size bytes)" }

    # ---- static checks (no install) -------------------------------------
    if (-not $SkipChecks) {
        $stampinf = Join-Path $kitRoot "bin\$toolsVer\x64\stampinf.exe"
        $infverif = Join-Path $kitRoot "Tools\$toolsVer\x64\infverif.exe"
        if (-not (Test-Path $infverif)) { $infverif = (Get-ChildItem (Join-Path $kitRoot 'Tools') -Recurse -Filter infverif.exe -ErrorAction SilentlyContinue | Select-Object -First 1).FullName }

        $infSrc = Join-Path $srcDir 'uberdisplay_usbflt.inf'
        $infDst = Join-Path $outDir 'uberdisplay_usbflt.inf'
        Copy-Item $infSrc $infDst -Force
        Copy-Item (Join-Path $root 'winusb-inf\uberdisplay_accessory.inf') $outDir -Force

        if (Test-Path $stampinf) {
            & $stampinf -f "$infDst" -d '*' -a "$stampArch" -v '1.0.0.0' -k $kmdfVer
            Write-Host "stampinf: $infDst (arch $stampArch)"
        }
        if ($infverif -and (Test-Path $infverif)) {
            Write-Host "infverif (filter, universal):"
            & $infverif /u "$infDst"
            Write-Host "infverif (accessory, universal):"
            & $infverif /u (Join-Path $outDir 'uberdisplay_accessory.inf')
        }

        # MSVC /analyze with the WDK driver ruleset + EspXEngine (SAL) plugin.
        $ruleset = Join-Path $kitRoot 'CodeAnalysis\DriverRecommendedRules.ruleset'
        # EspXEngine.dll ships with the MSVC toolset (next to cl.exe).
        $espx = @(
            (Join-Path $clDir 'EspXEngine.dll'),
            (Join-Path $kitRoot "bin\$toolsVer\x64\EspXEngine.dll")
        ) | Where-Object { Test-Path $_ } | Select-Object -First 1
        if ((Test-Path $ruleset) -and $espx) {
            Write-Host "code analysis (/analyze, DriverRecommendedRules):"
            $env:ESPXToolsPath = Split-Path -Parent $espx
            $anFlags = @('/c','/nologo','/W4','/Od','/GS','/GR-','/kernel','/Zl',
                         '/analyze:quiet','/analyze:plugin','EspXEngine.dll',
                         "/analyze:ruleset$ruleset")
            foreach ($s in $srcFiles) {
                & $cl @anFlags @incs @defs "/Fo$outDir\analyze_$([IO.Path]::GetFileNameWithoutExtension($s)).obj" "$s" |
                    Where-Object { $_ -notmatch 'wdfrequest\.h|C4324|padded due to alignment' -and $_ -notmatch '^\s*[a-z_]+\.c\s*$' }
            }
            Write-Host "code analysis complete (no findings printed above = clean)."
        }
    }
}

Write-Host ""
Info "==================== SUMMARY ===================="
$results | Format-Table -AutoSize
# Exit non-zero if any requested arch failed to build (skips are allowed).
if ($results | Where-Object { $_.Status -like '*FAILED*' }) { exit 1 }
exit 0
