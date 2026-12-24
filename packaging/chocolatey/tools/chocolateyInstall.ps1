$ErrorActionPreference = 'Stop'
$packageArgs = @{
  packageName    = 'paranoia'
  fileType       = 'exe'
  url64bit       = 'https://github.com/d2rkzzz/Paranoia/releases/download/v0.4.2/Paranoia_0.4.2_x64-setup.exe'
  checksum64     = 'BFE7C0F1AFAFD0F4E15A5603528DFD77E4DBA4F9EE5DB4F8AD2490A7EAFCC3E6'
  checksumType64 = 'sha256'
  silentArgs     = '/S'
  validExitCodes = @(0)
  softwareName   = 'Paranoia*'
}
Install-ChocolateyPackage @packageArgs
