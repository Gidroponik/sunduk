param(
    [Parameter(Mandatory = $false)]
    [string]$ExecutablePath = ""
)

$ErrorActionPreference = "Stop"

if ([string]::IsNullOrWhiteSpace($ExecutablePath)) {
    $candidates = @(
        (Join-Path $PSScriptRoot "..\target\release\rustyrar-desktop.exe"),
        (Join-Path $PSScriptRoot "..\target\debug\rustyrar-desktop.exe"),
        (Join-Path $PSScriptRoot "..\target\release\rustyrar.exe"),
        (Join-Path $PSScriptRoot "..\target\debug\rustyrar.exe")
    )
    foreach ($c in $candidates) {
        if (Test-Path -LiteralPath $c) {
            $ExecutablePath = (Resolve-Path -LiteralPath $c).Path
            break
        }
    }
}

if ([string]::IsNullOrWhiteSpace($ExecutablePath) -or -not (Test-Path -LiteralPath $ExecutablePath)) {
    throw "RustyRAR executable not found. Build the project first or pass -ExecutablePath."
}

$hkcu = [Microsoft.Win32.Registry]::CurrentUser
$icon = "$ExecutablePath,0"
$extensions = @(".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".zst")

function Set-ShellCommand([string]$subKey, [string]$label, [string]$cmd) {
    $key = $hkcu.CreateSubKey($subKey, $true)
    $key.SetValue("", $label)
    $key.SetValue("Icon", $icon)
    $key.Dispose()

    $cmdKey = $hkcu.CreateSubKey("$subKey\command", $true)
    $cmdKey.SetValue("", $cmd)
    $cmdKey.Dispose()
}

# Menu item inside a submenu: Explorer reads the label from MUIVerb.
function Set-SubMenuItem([string]$subKey, [string]$label, [string]$cmd) {
    $key = $hkcu.CreateSubKey($subKey, $true)
    $key.SetValue("MUIVerb", $label)
    $key.SetValue("Icon", $icon)
    $key.Dispose()

    $cmdKey = $hkcu.CreateSubKey("$subKey\command", $true)
    $cmdKey.SetValue("", $cmd)
    $cmdKey.Dispose()
}

# Remove the flat entries that versions before the submenu wrote.
$legacyKeys = @(
    "Software\Classes\*\shell\RustyRAR.Compress",
    "Software\Classes\Directory\shell\RustyRAR.Compress",
    "Software\Classes\Applications\rustyrar-desktop.exe\shell\RustyRAR.ExtractHere",
    "Software\Classes\Applications\rustyrar-desktop.exe\shell\RustyRAR.ExtractFolder"
)
foreach ($ext in $extensions) {
    $legacyKeys += "Software\Classes\SystemFileAssociations\$ext\shell\RustyRAR.Open"
    $legacyKeys += "Software\Classes\SystemFileAssociations\$ext\shell\RustyRAR.ExtractHere"
    $legacyKeys += "Software\Classes\SystemFileAssociations\$ext\shell\RustyRAR.ExtractFolder"
}
foreach ($k in $legacyKeys) {
    $hkcu.DeleteSubKeyTree($k, $false)
}

Set-ShellCommand "Software\Classes\*\shell\RustyRAR.Compress" "Compress with RustyRAR" "`"$ExecutablePath`" create `"%1.zip`" `"%1`""
Set-ShellCommand "Software\Classes\Directory\shell\RustyRAR.Compress" "Compress with RustyRAR" "`"$ExecutablePath`" create `"%1.zip`" `"%1`""

# Register in Windows native "Open with..." dialog for archive extensions
$appKey = $hkcu.CreateSubKey("Software\Classes\Applications\rustyrar-desktop.exe", $true)
$appKey.SetValue("FriendlyAppName", "RustyRAR")
$appKey.Dispose()
$appIcon = $hkcu.CreateSubKey("Software\Classes\Applications\rustyrar-desktop.exe\DefaultIcon", $true)
$appIcon.SetValue("", $icon)
$appIcon.Dispose()
$appCmd = $hkcu.CreateSubKey("Software\Classes\Applications\rustyrar-desktop.exe\shell\open\command", $true)
$appCmd.SetValue("", "`"$ExecutablePath`" `"%1`"")
$appCmd.Dispose()
$supKey = $hkcu.CreateSubKey("Software\Classes\Applications\rustyrar-desktop.exe\SupportedTypes", $true)

# One "RustyRAR" submenu per extension, instead of three flat entries.
foreach ($ext in $extensions) {
    $supKey.SetValue($ext, "")
    $menuKey = "Software\Classes\SystemFileAssociations\$ext\shell\RustyRAR"
    $menu = $hkcu.CreateSubKey($menuKey, $true)
    $menu.SetValue("MUIVerb", "RustyRAR")
    $menu.SetValue("Icon", $icon)
    $menu.SetValue("SubCommands", "")
    $menu.Dispose()

    Set-SubMenuItem "$menuKey\shell\open" "Open with RustyRAR" "`"$ExecutablePath`" `"%1`""
    Set-SubMenuItem "$menuKey\shell\extract_here" "Extract Here" "`"$ExecutablePath`" extract --here `"%1`""
    Set-SubMenuItem "$menuKey\shell\extract_folder" "Extract to Folder" "`"$ExecutablePath`" extract --to-folder `"%1`""
}
$supKey.Dispose()

Write-Host "Registered the RustyRAR submenu and Open With entries under HKCU using $ExecutablePath"
