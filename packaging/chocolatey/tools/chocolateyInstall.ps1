$ErrorActionPreference = 'Stop'
$packageArgs = @{
  packageName    = 'paranoia'
  fileType       = 'exe'
  url64bit       = 'https://github.com/d2rkzzz/Paranoia/releases/download/v0.3.5/Paranoia_0.3.5_x64-setup.exe'
  checksum64     = '0E0ADD2DB6191132B804A9F3622CF708845581D2723188F641A74B255E3BC06F'
  checksumType64 = 'sha256'
  silentArgs     = '/S'
  validExitCodes = @(0)
  softwareName   = 'Paranoia*'
}
Install-ChocolateyPackage @packageArgs
