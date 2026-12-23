$ErrorActionPreference = 'Stop'
$packageArgs = @{
  packageName    = 'paranoia'
  fileType       = 'exe'
  url64bit       = 'https://github.com/d2rkzzz/Paranoia/releases/download/v0.4.0/Paranoia_0.4.0_x64-setup.exe'
  checksum64     = '716C6E06DBED66320B523D4DB14984396A2509D2B3ACB0D5BCEE5D2E2B060503'
  checksumType64 = 'sha256'
  silentArgs     = '/S'
  validExitCodes = @(0)
  softwareName   = 'Paranoia*'
}
Install-ChocolateyPackage @packageArgs
