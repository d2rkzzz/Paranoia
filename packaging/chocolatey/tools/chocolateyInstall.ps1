$ErrorActionPreference = 'Stop'
$packageArgs = @{
  packageName    = 'paranoia'
  fileType       = 'exe'
  url64bit       = 'https://github.com/d2rkzzz/Paranoia/releases/download/v0.4.3/Paranoia_0.4.3_x64-setup.exe'
  checksum64     = '135BAEA4D891F50748C093C5FFB08FE038014AC5122C33E0C2F8B30C013EE4FA'
  checksumType64 = 'sha256'
  silentArgs     = '/S'
  validExitCodes = @(0)
  softwareName   = 'Paranoia*'
}
Install-ChocolateyPackage @packageArgs
