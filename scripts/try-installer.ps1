# Installs the program, checks that it works and removes it again. Meant for a clean machine: it
# would also remove a Sunduk that is already installed.
$ErrorActionPreference = "Stop"
Set-Location "$PSScriptRoot\.."

$folder = "$env:LOCALAPPDATA\Programs\Sunduk"
$menu = "HKCU:\Software\Classes\*\shellex\ContextMenuHandlers\Sunduk"
if (Test-Path $folder) { throw "Sunduk is already installed here" }

$setup = Start-Process (Resolve-Path target\dist\Sunduk-windows-x64-setup.exe) /S -Wait -PassThru
if ($setup.ExitCode) { throw "the installer returned $($setup.ExitCode)" }
foreach ($file in "sunduk-desktop.exe", "sunduk.exe", "sunduk_shell.dll", "LICENSE", "Uninstall.exe") {
    if (-not (Test-Path "$folder\$file")) { throw "$file is not installed" }
}
if (-not (Test-Path -LiteralPath $menu)) { throw "no menu in Explorer" }
$types = ".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".zst"
foreach ($type in $types) {
    $program = (Get-ItemProperty "HKCU:\Software\Classes\$type").'(default)'
    if ($program -ne "Sunduk$type") { throw "$type opens in '$program'" }
}

& "$folder\sunduk.exe" create target\try.zip README.md
if ($LASTEXITCODE) { throw "the installed program cannot create an archive" }
& "$folder\sunduk.exe" test target\try.zip
if ($LASTEXITCODE) { throw "the installed program cannot test an archive" }

# With "_?=" the uninstaller works from its own folder, so -Wait waits for all of it.
Start-Process "$folder\Uninstall.exe" "/S _?=$folder" -Wait
if (Test-Path "$folder\sunduk-desktop.exe") { throw "the program is still there" }
if (Test-Path -LiteralPath $menu) { throw "the menu is still there" }
foreach ($type in $types) {
    if (Test-Path "HKCU:\Software\Classes\Sunduk$type") { throw "$type is still taken" }
}
