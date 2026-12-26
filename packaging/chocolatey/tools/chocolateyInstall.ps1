$ErrorActionPreference = 'Stop'
$packageArgs = @{
  packageName    = 'paranoia'
  fileType       = 'exe'
  url64bit       = 'https://github.com/d2rkzzz/Paranoia/releases/download/v0.5.1/Paranoia_0.5.1_x64-setup.exe'
  checksum64     = '0360A1C9741D164F61657B1E289D145E28CB9E767371C20F5C2122A261EA2C84'
  checksumType64 = 'sha256'
  silentArgs     = '/S'
  validExitCodes = @(0)
  softwareName   = 'Paranoia*'
}
Install-ChocolateyPackage @packageArgs
