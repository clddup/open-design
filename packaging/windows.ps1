$ErrorActionPreference = "Stop"
Set-Location "$PSScriptRoot\.."
$compiler = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
if (!(Test-Path $compiler)) { $compiler = (Get-Command ISCC.exe).Source }
cargo build --locked --release --workspace
if ($LASTEXITCODE) { throw "Build failed" }
$meta = cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json
$version = ($meta.packages | Where-Object name -eq "od-desktop").version
New-Item -Force -ItemType Directory 'target\packaging' | Out-Null
python packaging/licenses.py target/packaging/ThirdPartyNotices.txt release
if ($LASTEXITCODE) { throw "Notice generation failed" }
& $compiler "/DAppVersion=$version" "packaging\windows.iss"
if ($LASTEXITCODE) { throw "ISCC failed" }
