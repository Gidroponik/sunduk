$ErrorActionPreference = "Stop"

$hkcu = [Microsoft.Win32.Registry]::CurrentUser
$subKeys = @(
    "Software\Classes\*\shell\RustyRAR.Compress",
    "Software\Classes\Directory\shell\RustyRAR.Compress",
    "Software\Classes\Applications\rustyrar-desktop.exe"
)

foreach ($ext in @(".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".zst")) {
    # Current layout: one "RustyRAR" submenu per extension
    $subKeys += "Software\Classes\SystemFileAssociations\$ext\shell\RustyRAR"
    # Older layout: three flat entries per extension
    $subKeys += "Software\Classes\SystemFileAssociations\$ext\shell\RustyRAR.Open"
    $subKeys += "Software\Classes\SystemFileAssociations\$ext\shell\RustyRAR.ExtractHere"
    $subKeys += "Software\Classes\SystemFileAssociations\$ext\shell\RustyRAR.ExtractFolder"
}

foreach ($k in $subKeys) {
    $hkcu.DeleteSubKeyTree($k, $false)
}

Write-Host "Removed RustyRAR per-user Explorer context menu entries from HKCU."
