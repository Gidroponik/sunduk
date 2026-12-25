# Makes the installer, the portable version and the checksums in target\dist from a release build.
param([string]$MakeNsis = "makensis")
$ErrorActionPreference = "Stop"
Set-Location "$PSScriptRoot\.."

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$dist = "target\dist"
$portable = "target\portable\Sunduk"
foreach ($folder in $dist, $portable) {
    if (Test-Path $folder) { Remove-Item $folder -Recurse -Force }
    New-Item -ItemType Directory $folder | Out-Null
}

$program = "sunduk-desktop.exe", "sunduk.exe", "sunduk_shell.dll" | ForEach-Object { "target\release\$_" }
# A clean Windows does not have the Visual C++ runtime, so nothing may ask for it.
foreach ($file in $program) {
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes((Resolve-Path $file)))
    if ($text -match "(?i)(vcruntime|msvcp)\d+(_\d)?\.dll") { throw "$file needs $($Matches[0])" }
}

& $MakeNsis -V2 "-DAPP_VERSION=$version" "-DOUT_FILE=..\$dist\Sunduk-windows-x64-setup.exe" scripts\installer.nsi
if ($LASTEXITCODE) { throw "makensis failed" }

Copy-Item ($program + "README.md", "README.ru.md", "LICENSE") $portable
Copy-Item licenses\UnRAR.txt "$portable\LICENSE-UnRAR.txt"
Compress-Archive $portable "$dist\Sunduk-windows-x64-portable.zip"

# All sums first: the file with them must not be counted.
$sums = Get-ChildItem $dist | Get-FileHash -Algorithm SHA256 |
    ForEach-Object { "$($_.Hash.ToLower())  $(Split-Path $_.Path -Leaf)" }
$sums | Out-File "$dist\SHA256SUMS.txt" -Encoding ascii
